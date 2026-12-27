# Viper's parley fork: patch ledger

This repository is a fork of [parley](https://github.com/linebender/parley)
kept by the Viper project, for its `fontique` and `parley_engine` crates.
Its `viper/*` branches carry a small set of patches on top of exact release
commits; `main` and every other branch are not Viper's and follow their own
history. Viper builds `fontique` and `parley_engine` from one exact commit
of a `viper/*` branch, through Cargo `[patch.crates-io]` entries; parley's
other crates (`parley`, `parlance`, `parley_data`, `parley_emoji`) stay on
crates.io.

This file is the canonical ledger of those patches. Viper's own record of
the fork (how the pin moves, the gate step that checks it, the cargo-deny
source and the licence obligations) is its ADR 0019, "Local text".

Base: 6e1143dda817360dd3a2a64f9133c6e5dfabd881
Branch: viper/fontique-0.12.0

## Rules

- **Branches.** One long-lived branch per fontique release,
  `viper/fontique-<version>`, created at the commit the crates.io package
  names (`6e1143dda8`, the `v0.12.0` tag, for fontique 0.12.0). A `viper/*`
  branch is never force-pushed, and never deleted while any Viper revision
  pins a commit on it.
- **Markers.** Every changed hunk carries `VIPER-PATCH(<id>)` in a comment,
  with `<id>` matching `[a-z0-9-]+` and naming a row of the ledger below.
  Every file that differs from the base, apart from this one, carries a
  marker. Viper's gate step `fontique-fork` fails when the marker ids in
  the pinned commit differ from the ledger ids, or when a changed file
  carries no marker.
- **Commits.** Each commit's message starts with the markers of the patches
  it carries. `local-name-index` and `lazy-generic-families` change the
  same functions of the same files, so they came in one commit.
- **Upstream.** Each patch is a change of Viper's own. linebender's LLM
  policy (https://linebender.org/wiki/llm-policy/) asks for reports and
  descriptions in a person's own words, so their reports wait for one; the
  ledger says so until a report exists. A patch is dropped when a crates.io
  release has the change (or upstream's own equivalent): the next branch,
  `viper/fontique-<version>`, starts from that release with only the
  patches still needed, and the fork goes with the last of them.
- **Licences.** fontique and parley_engine are Apache-2.0 OR MIT (`LICENSE-APACHE`,
  `LICENSE-MIT`). The patched files keep their notices and stay available
  under both here; the licence files are unchanged.

## Ledger

| Id | Upstream | Files | Viper proof |
|---|---|---|---|
| local-name-index | Viper's own; report pending (owner, own words) | `fontique/src/backend/fontconfig.rs`, `fontique/src/collection/mod.rs` | `viper-text` `fontique_fork::every_face_is_found_by_its_names_through_the_index` |
| lazy-generic-families | Viper's own; report pending (owner, own words) | `fontique/src/backend/fontconfig.rs`, `fontique/src/collection/mod.rs`, `fontique/src/generic.rs` | `viper-text` `fontique_fork::generic_families_are_sorted_at_first_use` |
| registry-deps | Viper-only; never offered | `Cargo.toml` (the workspace root) | `viper-text` `fontique_fork::every_face_is_found_by_its_names_through_the_index` |
| substitute-coverage | fixed upstream in linebender/parley#1031 (ba986b0), unreleased: drop at the pin | `parley_engine/src/shape/cluster.rs` | `viper-text` `cluster_equivalence::space_and_hyphen_substitutes_stay_in_the_primary` |
| cluster-equivalence | Viper's own; report pending (owner) | `parley_engine/src/shape/cluster.rs` | `viper-text` `cluster_equivalence::canonical_equivalents_stay_in_the_primary` |
| stable-file-ids | Viper's own; upstream candidate, report pending (owner, own words) | `fontique/src/source_cache.rs` | `viper-text` `fontique_fork::a_font_file_mapped_again_keeps_its_data_id` |
| scan-order | Viper's own; upstream candidate, report pending (owner, own words) | `fontique/src/scan.rs`, `fontique/src/family_name.rs`, `fontique/src/collection/mod.rs` (the test hook `Collection::scanned_families`) | `viper-text` `fontique_fork::scanned_faces_are_listed_in_one_order` |

## local-name-index

`Collection::local_fonts(name)` returns the system faces one of whose full
names (any language) or whose PostScript name is `name`, compared ASCII
case-insensitively, each with its family and as `Collection::family` lists
it. On fontconfig the names come from an index read once from fontconfig's
cache (`FC_FULLNAME`, every value, and `FC_POSTSCRIPT_NAME`), at the first
call: no family is sorted and only the matching faces' files are opened.
A caller matching CSS's `local()` would otherwise sort every family and
open every face to read its names. It returns `None` on the other backends,
and when a matching face's prepared pattern names another family, so the
caller can search the families itself.

## lazy-generic-families

fontconfig's `SystemFonts::new` sorted every generic family (`FcFontSort`
and `FcFontRenderPrepare` over the whole font set, eight times) when a
collection with system fonts was made. Each is now sorted the first time
`Collection::generic_families` asks for it, kept per process in the system
part every clone shares. The sort and its answer are unchanged.
`Collection::sorted_generic_families` (hidden) counts the sorted ones, for
tests.

## registry-deps

`Cargo.toml` (the workspace root): `[workspace.dependencies]` names
`parlance = { version = "0.1.1", default-features = false }`,
`parley_data = { version = "0.12.0", default-features = false }` and
`parley_emoji = { version = "0.12.0", default-features = false }` without
their paths. fontique and parley_engine take them through
`workspace = true`, so a git dependency on either builds against the
published crates, the ones parley 0.12.0 from crates.io uses too, and Viper
takes only `fontique` and `parley_engine` from here: its `Cargo.lock`
changes only their source lines. The workspace's other members build
against the published crates as well. Viper's gate step `fontique-fork`
fails when another package of this repository reaches its graph.

## substitute-coverage

`CharCluster::calculate_coverage` (`parley_engine/src/shape/cluster.rs`):
a no-break or fixed-width space (U+00A0, U+2000 to U+200A, U+202F, U+205F)
counts as covered by a face that maps U+0020, and U+2011 (non-breaking
hyphen) by a face that maps U+2010. harfrust already draws them with those
glyphs, and the space's width by its type, once the face is chosen, so only
the coverage decision changes: a face with U+0020 keeps such a space rather
than handing it to a fallback face with other metrics. This is upstream's
own change, linebender/parley#1031 (`ba986b0`, after 0.12.0), carried
unchanged apart from 0.12.0's names (`contributes_to_shaping`, an `Fn`
callback); it is dropped at the first release that has it.

## cluster-equivalence

`CharCluster::calculate_coverage` (`parley_engine/src/shape/cluster.rs`)
tried the cluster as written and one pairwise normalization step (one
character into two, two into one). Past those, a face now also covers a
cluster when it maps every character of:

- the cluster's full canonical decomposition (NFD: singleton and recursive
  decompositions, clusters of any length, marks in canonical order); or
- that decomposition recomposed mark by mark where the face maps each
  composition, as the shaper recomposes it: a mark composes with the last
  starter when no character between them blocks it (UAX #15) and the face
  maps the composed character, else it stays. This is the cluster's NFC
  whenever the face maps each step on the way to it; a face that maps only
  the NFC (U+1E69 without U+1E63 for s U+0323 U+0307) would leave the shaper
  drawing `.notdef`, so it does not cover the cluster.

So a face keeps every cluster CSS Fonts 4's cluster matching counts as its
own ("canonically equivalent sequences"), and no cluster the shaper would
draw with `.notdef`. A character of the cluster as written keeps its flags
in its equivalents, so a variation selector stays out of coverage. The NFD
is computed once per cluster, and only when the face's coverage of the
cluster as written and of the pairwise step is incomplete; the recomposition
runs per face, only when the decomposition has a mark. A one-character
cluster takes Parley's own one-step decomposition first: with none (most
CJK), or with a pairwise expansion whose two parts decompose no further
(Japanese kana with a voicing mark, é), its NFD and recompositions would
only repeat forms already scored, so neither is built. Only a singleton, a
decomposition of several levels or a cluster of two or more characters
takes the full path. The unit tests are `shape::cluster::tests::equivalents`;
one of them scores every code point with a canonical decomposition (and a
sample without) on both paths, on three face sets, and finds the same
coverage in every face.

## stable-file-ids

`load_blob` (`fontique/src/source_cache.rs`) wrapped each mapping of a font
file in a new `Blob`, with a new data id. A file whose last holder dropped
it (a shared cache's entries are weak, and a `SourceCache` prunes its own)
came back from the next query as new font data, so every cache keyed by
blob id (Parley's and Viper's shaping data, a renderer's typefaces) missed
and built the same face again, once per mapping. `load_blob` now keeps,
per process, one entry per file: by the open file's device and inode on
Unix (its path elsewhere), the length and modification time it was mapped
at and the data id it was given. A later mapping of the same version gets
that id back (`Blob::from_raw_parts`); a file rewritten in place has
another length or modification time, so it gets a new id, which replaces
its entry, and a file replaced by another has another inode, so another
entry. The table holds no bytes, only a few words per file, never one
entry per version, and its lock is taken only when a file is mapped, never
on a cache hit. The mapping's lifetime is unchanged: it is released with
its last holder, as before. The unit tests are `source_cache::tests`.

## scan-order

The backends that scan font files (`ScannedCollection`,
`fontique/src/scan.rs`: CoreText's and Android's) made their families in the
order the files came in, and CoreText's come from a hash set, so in another
order in each process. A family listed its fonts in that order, and a caller
that takes a family's first font of a name got one or another: on macOS
26.7.1 two faces have the full name `.SF Compact`, and each answered about
half of the processes. Now the order decides nothing. The files are still
read in the order given, which keeps processes that scan at the same moment
from reading the same files in step, and then:

- a family lists its fonts by file path and index in the file;
- a family's name is spelled as its lowest font by path and index spells it,
  when its files differ;
- a name two families claim leads to the one with the lowest font. A family
  that so loses its own name joins the family that has it, so its fonts are
  still found by it.

The scan notes the last two where it meets them and settles them once every
font is known, so a font set without such a conflict allocates what it did
before. The order can still decide how a family's further names are spelled
when files differ in case. Only `Collection::family_names` shows that, and
it isn't part of what Viper Basic gives: Viper only counts those names, in
tests. The unit tests are `scan::tests`, each over every order of its files.

`Collection::scanned_families` (hidden) is for tests alone: it scans the
files given and returns the families with their fonts, on every platform, so
Viper's proof runs on Linux, whose fontconfig backend scans no files. No
product code calls it.
