# Releasing

`magic_automations` and `magic_automations_vue` are released together, at
one version, by one click: **Actions → Release → Run workflow** on `main`,
with the version. `.github/workflows/release.yml` then:

1. sets the version in `Cargo.toml`, the lockfile and `vue/package.json`
   and dates the changelog's unreleased entry (`scripts/set-version.sh`),
   in the working tree only, and packs and verifies the crate at it;
2. runs CI on the commit released — the tree before the version is set; the
   version's own change is verified by step 1's `cargo package`, which
   builds the crate from its tarball — and packs the Vue package at the
   version;
3. waits for a maintainer to approve the `release` environment, then
   publishes the crate, then the Vue package;
4. only once both registries took the release, commits `release:
   v<version>` on the commit released, tags it `v<version>`, pushes the
   tag, and moves `main` to it.

The Vue package has no version of its own: it reads what the crate of the
same version serializes, so a release of either is a release of both, even
when only one of them changed. A release that only adds to either is a
patch (`0.3.1`); one that changes what the package reads — the JSON of a
rule, a log entry, a backtest or the listing — is a minor release of both
(`0.4.0`).

*Dry run* does steps 1 and 2 and publishes, commits and tags nothing.
Nothing is published from a workstation.

Before the click, the changelog's entry for the release is written: an
`## <version> — unreleased` (or `## Unreleased`) heading the release dates.
It says, for a caller upgrading, what in the API changed (the difference in
`public-api/`), any change in what the catalogue reads or the linter
finds — a relation named otherwise breaks the fact paths a caller stored,
and a new finding fails the lint of every application that runs it — and
any change in what the Vue package reads (the difference in
`vue/src/core/contract/`) or exports.

A release that fails half-way for a cause outside the code (a token, an
approval, the network) — the crate published, the package refused — is
finished by fixing that cause and running the failed jobs again: a
publication whose version its registry already has says so and succeeds. A failure that needs a change to the code needs a new
version. The release refuses a version that is not semver, one tagged
already, and a run on any branch but `main`. The tag is pushed on its own;
`main` is moved to it after, and refused when something was merged while
the release ran — the release is out all the same (both registries, the tag), and the tag is
merged into `main` by a pull request.

Nothing that compiles holds a credential. The `prepare` job packs and
verifies the tarball, the version set; the publishing job packs the same
tree again and publishes it without building it (`cargo publish
--no-verify`, in `scripts/publish-crate.sh`), so no build script or proc
macro runs next to a token. The Vue package is packed (`pnpm pack`, which
builds it) by the `vue-pack` job, with no credentials, and the tarball is
what the publishing job publishes, with npm's provenance. Every action is
pinned to a commit (`.github/dependabot.yml` proposes the new ones, and
those of the lockfiles, cargo's and npm's), CI's
`workflows` job runs [zizmor](https://docs.zizmor.sh) over the workflows,
and a scheduled workflow (`advisories.yml`) looks every day for an advisory
published against what the lockfile holds.

## Once, before the first release

- In the repository's settings, **Environments → New environment**
  `release`, with the maintainers who approve a release as its required
  reviewers.
- A crate's first version has no one to trust yet — crates.io attaches a
  Trusted Publisher only to a crate that exists — so 0.1.0 is published with
  a token, as the `release` environment's secret `CARGO_REGISTRY_TOKEN`: a
  crates.io token (Account Settings → API Tokens) with the scopes
  `publish-new` and `publish-update`.

- In the repository's settings, **Pages → Build and deployment → Source:
  GitHub Actions**, so the `Pages` workflow can publish the editor's demo at
  <https://rsansores.github.io/magic_automations/>, which both READMEs link
  to.

## Once, after the first release

Make the workflow the only publisher, and delete the token: on crates.io,
the crate's **Settings → Trusted Publishing → Add**: owner `rsansores`,
repository `magic_automations`, workflow `release.yml`, environment `release`.
Then delete the secret from the `release` environment and revoke the token.
The workflow still names `CARGO_REGISTRY_TOKEN` as a fallback, for a crate
whose trust is lost; set it only for as long as it takes to publish, and
revoke it after.

## The Vue package's first release

`magic_automations_vue` is first published by the release that follows
0.3.0, at its version. npm, like crates.io, trusts a publisher only for a
package that exists, so that release publishes it with a token:

- before the click, set the `release` environment's secret `NPM_TOKEN`: an
  npm granular access token, read and write on packages, allowed to publish
  new ones, of an account that may publish `magic_automations_vue`;
- after it, on npm, the package's **Settings → Trusted Publisher → GitHub
  Actions**: owner `rsansores`, repository `magic_automations`, workflow
  `release.yml`, environment `release` (`npm trust list
  magic_automations_vue` shows it);
- then delete `NPM_TOKEN` from the environment and revoke the token. The
  workflow still names it as a fallback, as it does `CARGO_REGISTRY_TOKEN`.

A dry run packs the package as the release would and publishes nothing:
run one first, and read the `vue-tarball` artifact.
