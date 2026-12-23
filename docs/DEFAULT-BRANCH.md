<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Plan: `next` becomes the default branch, and 2.0.0-beta.1 is released

For the owner. Nothing here happens by merging this PR into `next`: each step below is done by
hand, in order, when you are ready. (Claude does not merge PRs, change repository settings or
push to `main`.)

## Where things stand

- `main` holds Imai 1.x (Python, at the top level) and is the default branch. Release-please
  runs on pushes to `main`.
- `next` holds Imai 2 (Rust) with Imai 1.x kept in `legacy/`. Every commit on `main` is already
  in `next` (`git rev-list --count next..main` is 0), so `main` can be fast-forwarded to `next`.
- The 1.x download link (`releases/latest`) skips pre-releases, so a 2.0.0 beta does not
  replace it.

## Steps

1. **Merge Part 5 (#25), then this PR, into `next`.** CI green on `next`.
2. **Keep a home for 1.x fixes.** Create `release/1.x` from the current `main`:
   `git push origin origin/main:refs/heads/release/1.x`. Any 1.x fix goes there from now on;
   the legacy workflows build from tags, so they keep working.
3. **Make `next` the default branch.** GitHub → Settings → General → Default branch → `next`.
   New PRs then target `next` by themselves; open PRs keep their base.
4. **Protect `next` as `main` is protected.** Settings → Branches (or Rules): require a PR,
   require the Rust workflow's checks (rustfmt, Clippy/test/build on both systems, screenshots,
   fuzz, benchmarks, deny, audit, REUSE, the audit-file check), no force pushes.
5. **Release 2.0.0-beta.1 from `main`.** Open a PR from `next` into `main` and merge it (a fast
   forward: `main` gains Imai 2, with 1.x still in `legacy/` and on `release/1.x`).
   Release-please then opens its release PR; this PR's config change asks it for
   `2.0.0-beta.1` (`release-as`, `prerelease-type: beta`). Merge that release PR: it tags
   `v2.0.0-beta.1` and creates the GitHub pre-release; the Rust workflow attaches the Windows
   and Linux builds. Paste `docs/releases/2.0.0-beta.1.md` as the release notes.
6. **After the release:** remove `"release-as"` from `release-please-config.json` (in a small
   PR into `next`), so the next release is `2.0.0-beta.2` by itself.
7. **README:** this PR already describes Imai 2 beta.1 while pointing 1.x users at the 1.x
   download. When 2.0.0 ships, drop the 1.x section.

## Undo

Each step is reversible: switch the default branch back in Settings, reset `main` to
`release/1.x` (`git push --force-with-lease origin release/1.x:main`, only if nothing else was
merged), delete a pre-release and its tag.
