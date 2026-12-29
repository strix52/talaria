# Talaria fork

Talaria is based on [Look](https://github.com/kunkka19xx/look) by kunkka19xx and the Look contributors,
at commit [`3aec137`](https://github.com/kunkka19xx/look/commit/3aec137e245dc37e70a9d1b063632e38a580fab1).

Last synced upstream commit: 3aec137

## Removed features

Talaria removed these Look features. To restore one, port its code from Look
at commit `3aec137` and resolve conflicts by hand.

- macOS app and build tooling
- Linux app, packaging and CI (Nix, AUR, AppImage, deb)
- AI answers and web suggestions
- Lunar calendar and snow decorations
- Todo and Pomodoro
- Translation and dictionary
- Process search (`ps"`)
- Look's clipboard history (`c"`, `ci"`); `:clip` replaces it
- Running-apps strip
- Tile screen, split layout, weather, Now Playing, and quick toggles

## Changes sent upstream

| Change | Upstream |
| --- | --- |
| Ctrl+N launches a new app instance | [PR #785](https://github.com/kunkka19xx/look/pull/785), [issue #578](https://github.com/kunkka19xx/look/issues/578) |
| Windows hide on blur | [PR #783](https://github.com/kunkka19xx/look/pull/783) |
| Query-aware ranking | [Issue #784](https://github.com/kunkka19xx/look/issues/784) |
| Keep the empty search state steady while typing | [PR #800](https://github.com/kunkka19xx/look/pull/800) |
| Reuse the SQLite connection for URL history | [PR #802](https://github.com/kunkka19xx/look/pull/802) |

## Upstream sync

Talaria's history starts from a clean snapshot. It does not contain Look's history. Upstream
commits come in as new commits by the Talaria maintainer, with the upstream
commit credited in the message. Do not keep upstream authors or
`Co-authored-by` trailers: GitHub lists every commit author as a contributor.

1. Choose an upstream commit that fits the fork.
2. Run `git fetch upstream && git cherry-pick -n <sha>` to apply it without a commit.
3. Resolve conflicts and run the checks in [CONTRIBUTING.md](CONTRIBUTING.md).
4. Commit with your own identity. Write your own subject, then credit upstream in the body:

   ```text
   Upstream: kunkka19xx/look@<sha> (<upstream subject>) by <upstream author>
   ```

5. Update the last synced upstream commit above.

Never merge or push upstream branches or tags. Upstream is Linux and macOS
too; take only the Windows parts of a commit.

## Added in Talaria

- Notes pad (`:note`)
- Clipboard history for text and images, with multi-paste (`:clip`)
- Power commands (`:lock`, `:sleep`, `:hibernate`, `:signout`, `:restart`, `:shutdown`)
- Bundled OpenMono Kinky mono font, under the SIL Open Font License
- Apps-first quick search: plain search lists apps, shortcuts, settings and
  commands first, then at most 3 files, only from Desktop and Downloads. Settings
  > Advanced > Files in quick search (`quick_search_files`) turns those files
  off. `:files <name>` searches every indexed file.

## Later

An idea kept for after the current work.

- Whole-disk search through [Everything](https://www.voidtools.com/), beyond the
  indexed folders `:files` covers. It would only ever be reached through a
  command, typed with a leading `:`, and never appears in quick search.
