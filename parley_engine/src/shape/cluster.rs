// Copyright 2025 the Parley Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#![expect(missing_docs, reason = "Deferred")]
#![expect(missing_debug_implementations, reason = "Deferred")]

use core::cmp::Ordering;

use alloc::vec::Vec;
use icu_normalizer::properties::Decomposed;
// VIPER-PATCH(cluster-equivalence)
use icu_normalizer::DecomposingNormalizerBorrowed;
use icu_normalizer::properties::{
    CanonicalCombiningClassMapBorrowed, CanonicalDecompositionBorrowed,
};
use icu_properties::props::GeneralCategory;
use parley_emoji::{EmojiDFA, EmojiPresentationStyle, EmojiSegmentationCategory};

use crate::{CharInfo, analysis::AnalysisDataSources};

#[derive(Debug, Default)]
pub struct CharCluster {
    chars: Vec<Char>,
    map_len: u8,
    start: u32,
    end: u32,
    force_normalize: bool,
    comp: Form,
    decomp: Form,
    emoji_presentation_style: EmojiPresentationStyle,
    // VIPER-PATCH(cluster-equivalence)
    equivalents: Equivalents,
}

impl CharCluster {
    #[inline]
    pub fn range(&self) -> SourceRange {
        SourceRange {
            start: self.start,
            end: self.end,
        }
    }

    #[inline(always)]
    pub fn chars(&self) -> &[Char] {
        &self.chars
    }

    #[inline(always)]
    pub fn is_emoji(&self) -> bool {
        self.emoji_presentation_style.is_emoji()
    }
}

/// Source range of a cluster in code units.
#[derive(Copy, Clone)]
pub struct SourceRange {
    pub start: u32,
    pub end: u32,
}

#[derive(Copy, Clone, Debug, Default)]
pub struct Char {
    /// The character.
    pub ch: char,
    /// Whether the character
    pub is_control_character: bool,
    /// True if the character should be considered when mapping glyphs.
    pub contributes_to_shaping: bool,
    /// Indexes into the list of styles for the containing text run, to find the style applicable
    /// to this character.
    pub style_index: u16,
}

/// Whitespace class of a character.
///
/// All white space characters as defined
/// [by Unicode](https://www.unicode.org/Public/UCD/latest/ucd/PropList.txt) map to a variant of
/// this enum. The variants are based on the various sets of white space as in
/// [CSS Text 4][css-text-4].
///
/// A character maps to [`Whitespace::None`] if and only if that character's [`char::is_whitespace`]
/// is `false`.
///
/// [css-text-4]: https://www.w3.org/TR/css-text-4/
#[derive(Copy, Clone, PartialOrd, Ord, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Whitespace {
    /// Not white space.
    None = 0,

    /// Standard space.
    Space = 1,

    /// Non-breaking space (U+00A0).
    NoBreakSpace = 2,

    /// Ideographic space (U+3000).
    ///
    /// Note CSS Text 4 doesn't treat this space any differently from [`Self::OtherSpaceSeparator`],
    /// but some applications do.
    IdeographicSpace = 3,

    /// The Unicode "space separators" (category `Zs`), except for the standard space, non-breaking
    /// space and ideographic space.
    ///
    /// Applications may want to treat those three space separators differently from the general
    /// class of space separators.
    OtherSpaceSeparator = 4,

    /// Horizontal tab.
    Tab = 5,

    /// Newline (CR, LF, CRLF, LS, or PS).
    Newline = 6,

    /// Vertical tab, form feed and next line.
    ///
    /// These are Unicode `White_Space`, but CSS Text 4 § 4 says to treat them as visible glyphs.
    ///
    /// Note [`Self::Tab`] and some of [`Self::Newline`] are also in the Unicode `Cc` category.
    /// There are also `Cc` characters that aren't `White_Space` (those would be
    /// [`Whitespace::None`]).
    ControlWhitespace = 7,
    // NOTE: if you grow these variants more than eight, ensure you also update the encoding in
    // `GraphemeFlags`.
}

impl Whitespace {
    #[inline]
    pub(crate) const fn from_char(c: char) -> Self {
        // See https://www.unicode.org/Public/UCD/latest/ucd/PropList.txt.
        match c {
            ' ' => Self::Space,
            '\u{00A0}' => Self::NoBreakSpace,
            '\u{3000}' => Self::IdeographicSpace,
            // Ogham space mark, en quad through hair space, narrow no-break space, medium
            // mathematical space.
            '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' => {
                Self::OtherSpaceSeparator
            }
            '\t' => Self::Tab,
            // Newline, carriage return, line separator, paragraph separator.
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => Self::Newline,
            // Vertical tab, form feed, next line. These are `White_Space` that CSS says to render
            // as control characters.
            '\u{000b}' | '\u{000c}' | '\u{0085}' => Self::ControlWhitespace,
            _ => Self::None,
        }
    }

    /// Returns true for space or no break space.
    #[inline]
    pub fn is_space_or_nbsp(self) -> bool {
        matches!(self, Self::Space | Self::NoBreakSpace)
    }
}

/// A font's coverage of a character cluster.
///
/// This is the fraction `covered / total` of characters covered by a font. Coverages are ordered by
/// the value of the fraction (with `0 / 0` considered to be completely covered). Use, e.g.,
/// [`Self::cmp`] to compare coverages.
///
/// In the unlikely event there are more characters than this in the character cluster, the counts
/// are saturated to [`u8::MAX`].
#[derive(Copy, Clone, Eq, Debug)]
pub struct Coverage {
    /// The number of characters covered by the font.
    pub covered: u8,

    /// The number of characters counting towards coverage.
    pub total: u8,
}

impl Coverage {
    /// Zero coverage.
    ///
    /// Useful, for example, as a starting "best coverage," in case you're searching for a
    /// best-covering font.
    pub const NONE: Self = Self {
        covered: 0,
        total: u8::MAX,
    };

    /// Complete coverage, meaning all characters contributing to shaping are covered.
    ///
    /// A coverage compares equal to `COMPLETE` exactly when it is complete, see also
    /// [`Self::is_complete`].
    pub const COMPLETE: Self = Self {
        covered: u8::MAX,
        total: u8::MAX,
    };

    /// Returns `true` iff all characters are covered.
    #[inline(always)]
    #[must_use]
    pub fn is_complete(self) -> bool {
        self.covered >= self.total
    }
}

impl PartialEq for Coverage {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl PartialOrd for Coverage {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Coverage {
    /// Coverages are ordered by the value of the fraction `covered / total`.
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        // We check `is_complete` explicitly, such that fractions of `x / 0`, which are considered
        // complete, are ordered identically to other complete fractions. Cases other than those
        // with a denominator of 0 would have already been correctly ordered by value through the
        // cross-multiplication in the `(false, false)` arm, but note we now order all complete
        // fractions as `Ordering::Equal`.
        match (self.is_complete(), other.is_complete()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => (u16::from(self.covered) * u16::from(other.total))
                .cmp(&(u16::from(other.covered) * u16::from(self.total))),
        }
    }
}

impl CharCluster {
    #[inline]
    pub(crate) fn clear(&mut self) {
        self.chars.clear();
        self.map_len = 0;
        self.start = 0;
        self.end = 0;
        self.force_normalize = false;
        self.comp.clear();
        self.decomp.clear();
        self.emoji_presentation_style = EmojiPresentationStyle::Default;
        // VIPER-PATCH(cluster-equivalence)
        self.equivalents.clear();
    }

    #[inline(always)]
    fn len(&self) -> usize {
        self.chars.len()
    }

    /// Returns the primary style index for the cluster.
    #[inline(always)]
    pub fn style_index(&self) -> u16 {
        self.chars[0].style_index
    }

    #[inline(always)]
    fn contributes_to_shaping(ch: char, analysis_data_sources: &AnalysisDataSources) -> bool {
        let props = analysis_data_sources.properties(ch);
        crate::analysis::contributes_to_shaping(props.general_category(), props.script())
    }

    fn decomposed(&mut self, analysis_data_sources: &AnalysisDataSources) -> Option<&[Char]> {
        match self.decomp.state {
            FormState::Invalid => None,
            FormState::None => {
                self.decomp.state = FormState::Invalid;

                // Only attempt pairwise normalization (1 <-> 2 characters)
                if self.chars.len() != 1 {
                    return None;
                }

                let decomposer = analysis_data_sources.decomposing_normalizer();
                let decomp = decomposer.decompose(self.chars[0].ch);
                // VIPER-PATCH(cluster-equivalence): no decomposition, or a one-level expansion,
                // leaves no form past this step to score, so `decompose_fully` builds none.
                if !tests_force_full_path() && adds_nothing_past(&decomp, &decomposer) {
                    self.equivalents.computed = true;
                }
                match decomp {
                    Decomposed::Default | Decomposed::Singleton(_) => {
                        return None;
                    }
                    Decomposed::Expansion(a, b) => {
                        let mut copy = self.chars[0];
                        copy.ch = a;
                        copy.contributes_to_shaping =
                            Self::contributes_to_shaping(a, analysis_data_sources);
                        self.decomp.chars[0] = copy;

                        copy.ch = b;
                        copy.contributes_to_shaping =
                            Self::contributes_to_shaping(b, analysis_data_sources);
                        self.decomp.chars[1] = copy;

                        self.decomp.len = 2;
                    }
                }

                self.decomp.state = FormState::Valid;
                self.decomp.setup();
                Some(self.decomp.chars())
            }
            FormState::Valid => Some(self.decomp.chars()),
        }
    }

    fn composed(&mut self, analysis_data_sources: &AnalysisDataSources) -> Option<&[Char]> {
        match self.comp.state {
            FormState::Invalid => None,
            FormState::None => {
                self.comp.state = FormState::Invalid;

                // Only attempt pairwise normalization (1 <-> 2 characters)
                if self.chars.len() != 2 {
                    return None;
                }

                let composer = analysis_data_sources.composing_normalizer();
                let ch = composer.compose(self.chars[0].ch, self.chars[1].ch)?;

                let mut copy = self.chars[0];
                copy.ch = ch;
                copy.contributes_to_shaping =
                    Self::contributes_to_shaping(ch, analysis_data_sources);
                self.comp.chars[0] = copy;
                self.comp.len = 1;

                self.comp.state = FormState::Valid;
                self.comp.setup();
                Some(self.comp.chars())
            }
            FormState::Valid => Some(self.comp.chars()),
        }
    }

    // VIPER-PATCH(cluster-equivalence)
    /// Computes the cluster's full canonical decomposition (NFD) once per cluster: singleton and
    /// recursive decompositions included, for clusters of any length, in canonical order.
    fn decompose_fully(&mut self, analysis_data_sources: &AnalysisDataSources) {
        if self.equivalents.computed {
            return;
        }
        self.equivalents.computed = true;
        let mut nfd = core::mem::take(&mut self.equivalents.nfd);
        nfd.clear();
        let decomposer = const { DecomposingNormalizerBorrowed::new_nfd() };
        let chars = self.chars.iter().map(|c| c.ch);
        nfd.extend(
            decomposer
                .normalize_iter(chars)
                .map(|ch| self.equivalent(ch, analysis_data_sources)),
        );
        let equivalents = &mut self.equivalents;
        equivalents.differs = !nfd.iter().map(|c| c.ch).eq(self.chars.iter().map(|c| c.ch));
        equivalents.recomposes = nfd
            .iter()
            .skip(1)
            .any(|c| is_mark(c.ch, analysis_data_sources));
        equivalents.map_len = contributing(&nfd);
        equivalents.nfd = nfd;
    }

    // VIPER-PATCH(cluster-equivalence)
    /// `ch` as a character of one of the cluster's equivalents: a character of the cluster as
    /// written keeps its flags (so a variation selector stays out of coverage), another is a
    /// character the shaper maps with the cluster's style.
    fn equivalent(&self, ch: char, analysis_data_sources: &AnalysisDataSources) -> Char {
        self.chars
            .iter()
            .find(|c| c.ch == ch)
            .copied()
            .unwrap_or_else(|| Char {
                ch,
                is_control_character: false,
                contributes_to_shaping: Self::contributes_to_shaping(ch, analysis_data_sources),
                style_index: self.chars.first().map_or(0, |c| c.style_index),
            })
    }

    // VIPER-PATCH(cluster-equivalence)
    /// The coverage of the cluster's full decomposition recomposed mark by mark where the face
    /// maps each composition, as the shaper recomposes it: a mark composes with the last starter
    /// when nothing between them blocks it (UAX #15: each character between has a lower,
    /// non-zero combining class) and `covers` the composed character; else it stays. This is the
    /// cluster's NFC whenever the face maps each step on the way to it.
    fn recomposed_coverage(
        &mut self,
        covers: &impl Fn(char) -> bool,
        analysis_data_sources: &AnalysisDataSources,
    ) -> Coverage {
        let composer = analysis_data_sources.composing_normalizer();
        let classes = const { CanonicalCombiningClassMapBorrowed::new() };
        let Equivalents {
            nfd, recomposed, ..
        } = &mut self.equivalents;
        recomposed.clear();
        let mut starter = 0;
        for (i, c) in nfd.iter().enumerate() {
            let unblocked = i > 0
                && is_mark(c.ch, analysis_data_sources)
                && (starter + 1 == recomposed.len()
                    || recomposed
                        .last()
                        .is_some_and(|prev| classes.get_u8(prev.ch) < classes.get_u8(c.ch)));
            if unblocked
                && let Some(base) = recomposed.get_mut(starter)
                && let Some(composed) = composer.compose(base.ch, c.ch)
                && covers(composed)
            {
                base.ch = composed;
                base.contributes_to_shaping =
                    Self::contributes_to_shaping(composed, analysis_data_sources);
                continue;
            }
            recomposed.push(*c);
            if classes.get_u8(c.ch) == 0 {
                starter = recomposed.len() - 1;
            }
        }
        Mapper {
            chars: recomposed,
            map_len: contributing(recomposed),
        }
        .coverage(covers)
    }

    /// Calculate a candidate font's coverage of this character cluster.
    ///
    /// The callback `covers` should return whether the character is covered by the font under
    /// consideration. The coverage returned is the best coverage of the character cluster's
    /// characters, or the characters of its normalized forms (see
    /// <https://www.unicode.org/reports/tr15/>).
    ///
    // VIPER-PATCH(substitute-coverage): linebender/parley#1031 (ba986b0).
    /// No-break or fixed-width spaces also counts as covered if `covers` returns `true` for the
    /// regular space. The same holds for a non-breaking hyphen and hyphen.
    ///
    /// Coverages are ordered by how much of the cluster they cover, see [`Coverage`]. Note
    /// [`Coverage::total`] may be different from the count of [`Self::chars`], and may also differ
    /// between subsequent calls due to returning the best coverage of either the original
    /// characters or one of the normalized forms.
    pub fn calculate_coverage(
        &mut self,
        covers: impl Fn(char) -> bool,
        analysis_data_sources: &AnalysisDataSources,
    ) -> Coverage {
        let len = self.len();
        let mut best_coverage = Mapper {
            chars: &self.chars[..len],
            map_len: self.map_len,
        }
        .coverage(&covers);
        if best_coverage.is_complete() {
            return best_coverage;
        }
        if self.force_normalize && self.composed(analysis_data_sources).is_some() {
            let coverage = self.comp.coverage(&covers);
            if coverage > best_coverage {
                best_coverage = coverage;
                if coverage.is_complete() {
                    return best_coverage;
                }
            }
        }
        if self.decomposed(analysis_data_sources).is_some() {
            let coverage = self.decomp.coverage(&covers);
            if coverage > best_coverage {
                best_coverage = coverage;
                if coverage.is_complete() {
                    return best_coverage;
                }
            }
            if !self.force_normalize && self.composed(analysis_data_sources).is_some() {
                let coverage = self.comp.coverage(&covers);
                if coverage > best_coverage {
                    best_coverage = coverage;
                    if coverage.is_complete() {
                        return best_coverage;
                    }
                }
            }
        }
        // VIPER-PATCH(cluster-equivalence): past the pairwise step, the full decomposition, then
        // its recomposition where the face maps each composition. Most clusters have neither (the
        // pairwise step already decided so), and leave here at once, in every face.
        if !self.equivalents.computed {
            self.decompose_fully(analysis_data_sources);
        }
        if !self.equivalents.differs && !self.equivalents.recomposes {
            return best_coverage;
        }
        if self.equivalents.differs {
            let coverage = Mapper {
                chars: &self.equivalents.nfd,
                map_len: self.equivalents.map_len,
            }
            .coverage(&covers);
            if coverage > best_coverage {
                best_coverage = coverage;
                if coverage.is_complete() {
                    return best_coverage;
                }
            }
        }
        if self.equivalents.recomposes {
            let coverage = self.recomposed_coverage(&covers, analysis_data_sources);
            if coverage > best_coverage {
                best_coverage = coverage;
            }
        }

        best_coverage
    }

    /// Rebuilds `self` in-place using the existing allocation for the given grapheme.
    ///
    /// `chars` must yield the grapheme's characters with associated analysis info, and style index.
    ///
    /// `code_unit_offset_in_string` must be the byte offset of the grapheme's first character in the
    /// source string. When this method returns, its value is the byte offset just past the end of
    /// the grapheme in the source string.
    #[expect(clippy::cast_possible_truncation, reason = "Deferred")]
    #[inline]
    pub(crate) fn fill(
        &mut self,
        chars: impl Iterator<Item = (char, CharInfo, u16)>,
        code_unit_offset_in_string: &mut usize,
    ) {
        // Reset cluster but keep allocation
        self.clear();

        let mut force_normalize = false;
        let mut is_emoji = false;
        let mut map_len: u8 = 0;
        let mut emoji_dfa = EmojiDFA::new();
        let mut leading_is_emoji_presentation = false;
        let start = *code_unit_offset_in_string as u32;

        for (i, (ch, info, style_index)) in chars.enumerate() {
            *code_unit_offset_in_string += ch.len_utf8();
            force_normalize |= info.force_normalize();

            is_emoji |= info.is_emoji_or_pictograph();

            let mut is_emoji_presentation_selector = false;

            if is_emoji {
                if i == 0 {
                    leading_is_emoji_presentation = info.is_emoji_presentation();
                }

                let category = EmojiSegmentationCategory::from_codepoint(
                    ch as u32,
                    info.is_emoji(),
                    info.is_emoji_presentation(),
                    info.is_emoji_modifier(),
                    info.is_emoji_modifier_base(),
                    info.is_region_indicator(),
                );

                is_emoji_presentation_selector = category.is_presentation_selector();

                emoji_dfa.step_record(category);
            }

            // Variation selectors don't impact font coverage, and are default ignorable.
            // TODO: Is there a default ignorable flag we should be using instead?
            let contributes_to_shaping =
                info.contributes_to_shaping() && !is_emoji_presentation_selector;
            if contributes_to_shaping {
                map_len = map_len.saturating_add(1);
            }

            self.chars.push(Char {
                ch,
                contributes_to_shaping,
                style_index,
                is_control_character: info.is_control(),
            });
        }

        // Finalize cluster metadata
        let end = *code_unit_offset_in_string as u32;
        self.map_len = map_len;
        self.start = start;
        self.end = end;
        self.force_normalize = force_normalize;

        if is_emoji {
            self.emoji_presentation_style =
                emoji_dfa.presentation_style(leading_is_emoji_presentation);
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum FormState {
    None,
    Valid,
    Invalid,
}

#[derive(Clone, Debug)]
pub(crate) struct Form {
    chars: [Char; 2],
    len: u8,
    map_len: u8,
    state: FormState,
}

impl Default for Form {
    fn default() -> Self {
        Self::new()
    }
}

impl Form {
    fn new() -> Self {
        Self {
            chars: [Char::default(), Char::default()],
            len: 0,
            map_len: 0,
            state: FormState::None,
        }
    }

    fn clear(&mut self) {
        self.chars = [Char::default(), Char::default()];
        self.len = 0;
        self.map_len = 0;
        self.state = FormState::None;
    }

    #[inline(always)]
    fn chars(&self) -> &[Char] {
        &self.chars[..self.len as usize]
    }

    #[inline(always)]
    #[expect(clippy::cast_possible_truncation, reason = "Deferred")]
    fn setup(&mut self) {
        self.map_len = self
            .chars()
            .iter()
            .filter(|c| !c.is_control_character)
            .count() as u8;
    }

    #[inline(always)]
    fn coverage(&self, covers: &impl Fn(char) -> bool) -> Coverage {
        Mapper {
            chars: &self.chars[..self.len as usize],
            map_len: self.map_len,
        }
        .coverage(covers)
    }
}

// VIPER-PATCH(cluster-equivalence)
/// The cluster's canonical equivalents past the pairwise step (UAX #15).
#[derive(Clone, Debug, Default)]
struct Equivalents {
    /// Whether `nfd` holds this cluster's decomposition.
    computed: bool,
    /// Whether `nfd` differs from the cluster as written.
    differs: bool,
    /// Whether `nfd` has a mark after its first character, so a face may recompose it.
    recomposes: bool,
    /// The cluster's full canonical decomposition.
    nfd: Vec<Char>,
    /// The characters of `nfd` contributing to shaping.
    map_len: u8,
    /// `nfd` recomposed for the face being scored.
    recomposed: Vec<Char>,
}

// VIPER-PATCH(cluster-equivalence)
impl Equivalents {
    fn clear(&mut self) {
        self.computed = false;
        self.differs = false;
        self.recomposes = false;
        self.nfd.clear();
        self.map_len = 0;
        self.recomposed.clear();
    }
}

// VIPER-PATCH(cluster-equivalence)
/// Set by one unit test to score clusters on the full path, never skipping it.
#[cfg(test)]
static FULL_PATH: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

// VIPER-PATCH(cluster-equivalence)
/// Whether a unit test asks for the full path (never outside tests).
#[inline(always)]
fn tests_force_full_path() -> bool {
    #[cfg(test)]
    return FULL_PATH.load(core::sync::atomic::Ordering::Relaxed);
    #[cfg(not(test))]
    false
}

// VIPER-PATCH(cluster-equivalence)
/// Whether a one-character cluster's one-step decomposition `decomp` leaves nothing for the full
/// decomposition and its recompositions to add: none (its NFD is itself), or an expansion whose two
/// parts decompose no further (its NFD is that expansion, and recomposing it gives back the
/// expansion or the cluster as written). Japanese kana with a voicing mark are the common case,
/// tried in every Latin face before a CJK one.
fn adds_nothing_past(decomp: &Decomposed, decomposer: &CanonicalDecompositionBorrowed<'_>) -> bool {
    match *decomp {
        Decomposed::Default => true,
        Decomposed::Expansion(a, b) => {
            decomposer.decompose(a) == Decomposed::Default
                && decomposer.decompose(b) == Decomposed::Default
        }
        Decomposed::Singleton(_) => false,
    }
}

// VIPER-PATCH(cluster-equivalence)
/// Whether `ch` is a mark (general category M), the characters the shaper recomposes.
fn is_mark(ch: char, analysis_data_sources: &AnalysisDataSources) -> bool {
    matches!(
        analysis_data_sources.properties(ch).general_category(),
        GeneralCategory::NonspacingMark
            | GeneralCategory::SpacingMark
            | GeneralCategory::EnclosingMark
    )
}

// VIPER-PATCH(cluster-equivalence)
/// The count of `chars` contributing to shaping, saturated as [`Coverage`] counts.
fn contributing(chars: &[Char]) -> u8 {
    u8::try_from(chars.iter().filter(|c| c.contributes_to_shaping).count()).unwrap_or(u8::MAX)
}

struct Mapper<'a> {
    chars: &'a [Char],
    map_len: u8,
}

impl<'a> Mapper<'a> {
    /// Returns the coverage of characters contributing to shaping.
    // VIPER-PATCH(cluster-equivalence): kept inline, as on 0.12.0, now that the full
    // decomposition and the recomposition call it too (the substitute hunk below is unchanged).
    #[inline]
    fn coverage(&self, covers: &impl Fn(char) -> bool) -> Coverage {
        let mut mapped: u8 = 0;
        for c in self.chars.iter() {
            // VIPER-PATCH(substitute-coverage): linebender/parley#1031 (ba986b0).
            if c.contributes_to_shaping
                && (covers(c.ch)
                    // `harfrust` renders these with another character's glyph if the font lacks
                    // the character.
                    //
                    // `harfrust` also shapes a missing ideographic space with a space glyph, but
                    // it's preferable to have those come from an actual CJK font (which may not be
                    // the first font in the stack).
                    || match c.ch {
                        '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' => {
                            covers(' ')
                        }
                        '\u{2011}' => covers('\u{2010}'),
                        _ => false,
                    })
            {
                mapped = mapped.saturating_add(1);
            }
        }

        // If this assert is hit, some bookkeeping is wrong somewhere, but the returned coverage is
        // then simply considered to be complete.
        debug_assert!(
            mapped <= self.map_len,
            "Counted more covered characters than the number of characters we consider to be contributing."
        );

        Coverage {
            covered: mapped,
            total: self.map_len,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::shape::Whitespace;

    use super::Coverage;

    // VIPER-PATCH(cluster-equivalence): the coverage of canonical equivalents (and, with
    // substitute-coverage, the space and hyphen substitutes).
    mod equivalents {
        use alloc::string::String;
        use alloc::vec::Vec;

        use icu_normalizer::properties::Decomposed;
        use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};

        use super::super::{Char, CharCluster, Coverage, adds_nothing_past, contributing, is_mark};
        use crate::analysis::AnalysisDataSources;

        /// `text` as one cluster, flagged as the analysis flags it.
        fn cluster(text: &str) -> CharCluster {
            let sources = AnalysisDataSources::new();
            let chars: Vec<Char> = text
                .chars()
                .map(|ch| Char {
                    ch,
                    is_control_character: false,
                    contributes_to_shaping: CharCluster::contributes_to_shaping(ch, &sources),
                    style_index: 0,
                })
                .collect();
            CharCluster {
                map_len: contributing(&chars),
                force_normalize: text.chars().skip(1).any(|ch| is_mark(ch, &sources)),
                chars,
                ..CharCluster::default()
            }
        }

        /// Whether a face mapping exactly `mapped` covers `text` completely.
        fn covered(text: &str, mapped: &str) -> bool {
            let sources = AnalysisDataSources::new();
            cluster(text)
                .calculate_coverage(|ch| mapped.contains(ch), &sources)
                .is_complete()
        }

        #[test]
        fn as_written_and_the_pairwise_step() {
            assert!(covered("\u{E9}", "\u{E9}"));
            assert!(covered("\u{E9}", "e\u{301}"));
            assert!(covered("e\u{301}", "\u{E9}"));
            assert!(covered("\u{1E9B}", "\u{17F}\u{307}"));
            assert!(!covered("\u{E9}", "e"));
            assert!(!covered("a\u{308}", "a"));
        }

        /// Whether the one-step decomposition of `text` leaves the full path nothing to add.
        /// It reads the decision itself, never the test-only full-path switch that the exhaustive
        /// test sets while other tests run in parallel.
        fn skips(text: &str, sources: &AnalysisDataSources) -> bool {
            let decomposer = sources.decomposing_normalizer();
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => adds_nothing_past(&decomposer.decompose(ch), &decomposer),
                _ => false,
            }
        }

        #[test]
        fn only_singletons_and_deeper_decompositions_add_forms() {
            let sources = AnalysisDataSources::new();
            for (text, adds) in [
                ("\u{6F22}", false),
                ("\u{304C}", false),
                ("\u{E9}", false),
                ("\u{374}", true),
                ("\u{212B}", true),
                ("\u{1E69}", true),
                ("e\u{301}", true),
            ] {
                assert_eq!(!skips(text, &sources), adds, "{text:?}");
            }
            // が in a face with neither it nor its parts, then in one with its parts.
            assert!(!covered("\u{304C}", "x"));
            assert!(covered("\u{304C}", "\u{304B}\u{3099}"));
        }

        /// A face set of A's ruling: the faces' character sets, in list order.
        type Faces = [fn(char) -> bool; 2];

        fn latin(ch: char) -> bool {
            matches!(ch, ' '..='\u{24F}' | '\u{300}'..='\u{36F}')
        }

        fn ascii(ch: char) -> bool {
            matches!(ch, ' '..='~')
        }

        fn cjk(ch: char) -> bool {
            matches!(ch, '\u{3000}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7A3}')
                || matches!(ch, '\u{1100}'..='\u{11FF}')
        }

        /// Every composition whose full decomposition has three or more characters, and the
        /// letters, but none of the two-character intermediates (U+1E69 without U+1E63).
        fn composed_not_intermediate(ch: char) -> bool {
            let nfd = DecomposingNormalizerBorrowed::new_nfd();
            ch.is_ascii_alphanumeric() || nfd.normalize_iter(core::iter::once(ch)).count() >= 3
        }

        fn everything(_: char) -> bool {
            true
        }

        /// The coverage of `text` in each face of `faces`, by the fast or the full path.
        fn coverages(text: &str, faces: Faces, full: bool) -> [Coverage; 2] {
            let sources = AnalysisDataSources::new();
            let path = &super::super::FULL_PATH;
            path.store(full, core::sync::atomic::Ordering::Relaxed);
            let mut cluster = cluster(text);
            let result = faces.map(|face| cluster.calculate_coverage(face, &sources));
            path.store(false, core::sync::atomic::Ordering::Relaxed);
            result
        }

        #[test]
        fn the_fast_path_gives_every_answer_of_the_full_path() {
            let sources = AnalysisDataSources::new();
            let decomposer = sources.decomposing_normalizer();
            let sets: [(&str, Faces); 3] = [
                ("Latin only", [latin, ascii]),
                ("Latin then CJK", [latin, cjk]),
                (
                    "composed, not intermediate",
                    [composed_not_intermediate, everything],
                ),
            ];
            // Every code point with a canonical decomposition (Hangul syllables included), and
            // every 61st one without.
            let points: Vec<char> = (0..=0x10FFFF_u32)
                .filter_map(char::from_u32)
                .enumerate()
                .filter(|(i, ch)| decomposer.decompose(*ch) != Decomposed::Default || i % 61 == 0)
                .map(|(_, ch)| ch)
                .collect();
            for named in [
                '\u{304C}', '\u{3071}', '\u{E9}', '\u{212B}', '\u{2126}', '\u{1E69}', '\u{1D5}',
            ] {
                assert!(points.contains(&named), "{named:?}");
            }
            assert!(points.len() > 13_000, "{}", points.len());
            let mut wrong = Vec::new();
            for ch in points {
                let text = String::from(ch);
                for (name, faces) in &sets {
                    let (fast, full) = (
                        coverages(&text, *faces, false),
                        coverages(&text, *faces, true),
                    );
                    if fast != full || fast.map(|c| c.total) != full.map(|c| c.total) {
                        wrong.push(alloc::format!(
                            "U+{:04X} {name}: {fast:?} != {full:?}",
                            ch as u32
                        ));
                    }
                }
            }
            assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        }

        #[test]
        fn the_named_cases_take_the_path_their_decomposition_needs() {
            let sources = AnalysisDataSources::new();
            // が and ぱ: kana with a voicing mark; é: one level.
            for skipped in ["\u{304C}", "\u{3071}", "\u{E9}"] {
                assert!(skips(skipped, &sources), "{skipped:?}");
            }
            // Singletons (U+212B is U+00C5, U+2126 is U+03A9) and two levels (U+1E69, U+01D5).
            for full in ["\u{212B}", "\u{2126}", "\u{1E69}", "\u{1D5}"] {
                assert!(!skips(full, &sources), "{full:?}");
            }
            assert!(covered("\u{2126}", "\u{3A9}"));
            assert!(covered("\u{1D5}", "U\u{308}\u{304}"));
            assert!(covered("\u{1D5}", "\u{DC}\u{304}"));
            assert!(covered("\u{3071}", "\u{306F}\u{309A}"));
        }

        #[test]
        fn a_singleton_decomposition() {
            assert!(covered("\u{374}", "\u{2B9}"));
            assert!(covered("\u{212B}", "\u{C5}"));
            assert!(covered("\u{212B}", "A\u{30A}"));
            assert!(!covered("\u{374}", "x"));
        }

        #[test]
        fn a_multi_level_decomposition() {
            assert!(covered("\u{1E69}", "s\u{323}\u{307}"));
            assert!(covered("\u{1E69}", "\u{1E63}\u{307}"));
            assert!(!covered("\u{1E69}", "s\u{323}"));
        }

        #[test]
        fn three_characters_in_canonical_order() {
            // As written the dot above comes first; the decomposition puts the dot below
            // (class 220) before it (class 230), and recomposes s + U+0323 into U+1E63.
            assert!(covered("s\u{307}\u{323}", "\u{1E63}\u{307}"));
            assert!(covered("\u{1E61}\u{323}", "s\u{323}\u{307}"));
        }

        #[test]
        fn recomposition_needs_each_step_mapped() {
            // The shaper composes s + U+0323 only into a mapped U+1E63, so a face with U+1E69
            // alone would draw s as .notdef: the cluster is not covered.
            assert!(!covered("s\u{323}\u{307}", "\u{1E69}"));
            assert!(covered("s\u{323}\u{307}", "\u{1E63}\u{1E69}"));
        }

        #[test]
        fn recomposition_reaches_nfc() {
            let sources = AnalysisDataSources::new();
            let text = "e\u{323}\u{302}";
            let nfc: String = ComposingNormalizerBorrowed::new_nfc()
                .normalize(text)
                .into();
            assert_eq!(nfc, "\u{1EC7}");
            let mut cluster = cluster(text);
            let mapped = |ch| "\u{1EB9}\u{1EC7}".contains(ch);
            assert!(cluster.calculate_coverage(mapped, &sources).is_complete());
            let recomposed: String = cluster
                .equivalents
                .recomposed
                .iter()
                .map(|c| c.ch)
                .collect();
            assert_eq!(recomposed, nfc);
        }

        #[test]
        fn a_blocked_mark_stays() {
            // With U+00E2 unmapped, U+0302 stays after the a, and blocks U+0301 (both class
            // 230): a + U+0301 is not composed past it, so U+00E1 does not cover the a.
            assert!(!covered("a\u{302}\u{301}", "\u{E1}\u{302}"));
            assert!(covered("a\u{302}\u{301}", "\u{E2}\u{301}"));
            assert!(covered("a\u{302}\u{301}", "\u{E2}\u{1EA5}"));
            // A second mark of the class with nothing to compose with stays.
            assert!(!covered("a\u{301}\u{301}", "\u{E1}"));
            assert!(covered("a\u{301}\u{301}", "\u{E1}\u{301}"));
        }

        #[test]
        fn a_variation_selector_stays_out() {
            let sources = AnalysisDataSources::new();
            let mut cluster = cluster("\u{374}\u{FE0E}");
            cluster.chars[1].contributes_to_shaping = false;
            cluster.map_len = 1;
            let mapped = |ch| ch == '\u{2B9}';
            assert!(cluster.calculate_coverage(mapped, &sources).is_complete());
        }

        #[test]
        fn space_and_hyphen_substitutes() {
            for space in [
                '\u{A0}', '\u{2000}', '\u{2009}', '\u{200A}', '\u{202F}', '\u{205F}',
            ] {
                assert!(covered(space.encode_utf8(&mut [0; 4]), " "), "{space:?}");
            }
            assert!(covered("\u{2011}", "\u{2010}"));
            assert!(!covered("\u{3000}", " "));
            assert!(!covered("\u{2011}", "-"));
        }
    }

    #[test]
    fn ordering() {
        assert!(Coverage::NONE < Coverage::COMPLETE);

        assert_eq!(
            Coverage {
                covered: 0,
                total: 0,
            },
            Coverage::COMPLETE
        );
        assert_eq!(
            Coverage {
                covered: 5,
                total: 5,
            },
            Coverage::COMPLETE
        );
        assert_eq!(
            Coverage {
                // `covered` is greater than `total`, which shouldn't be produced by us, but is
                // possible because `Coverage`'s fields are `pub`.
                covered: 3,
                total: 2,
            },
            Coverage::COMPLETE
        );
        assert_eq!(
            Coverage {
                covered: 255,
                total: 255,
            },
            Coverage::COMPLETE
        );

        assert!(
            Coverage {
                covered: 4,
                total: 5,
            } > Coverage::NONE
        );
        assert!(
            Coverage {
                covered: 4,
                total: 5,
            } < Coverage::COMPLETE
        );

        assert!(
            Coverage {
                covered: 254,
                total: 255,
            } > Coverage::NONE
        );
        assert!(
            Coverage {
                covered: 254,
                total: 255,
            } < Coverage::COMPLETE
        );
    }

    #[test]
    fn whitespace() {
        // Test all code points from `NUL` up to the last `White_Space` character as defined in
        // https://www.unicode.org/Public/UCD/latest/ucd/PropList.txt.
        for c in '\u{0000}'..='\u{3000}' {
            let ws = Whitespace::from_char(c);
            assert!(
                c.is_whitespace() && ws != Whitespace::None
                    || !c.is_whitespace() && ws == Whitespace::None,
                "`Whitespace` should encode exactly all of Unicode's `White_Space` characters."
            );
        }
    }
}
