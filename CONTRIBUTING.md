# Contributing

For a workflow change, update the feedback journey. For a change to a component boundary, add a numbered decision under `docs/adr/` explaining the context, decision and consequences. Keep alternatives in the proposal until a decision is accepted.

Changes to the public SDK API belong in `api/openapi.yaml`. Describe compatibility with existing clients and update the contract notes. Keep team administration operations out of the SDK surface. Pull requests should state how the change was verified. Contributions to this repository are distributed under the [project license](LICENSE).

## Commit messages

Use Conventional Commits for every new PR commit. For local checks, install Node.js 24 and run these commands from the repository root:

```sh
npm ci --prefix .github/commitlint --ignore-scripts
git config --local core.hooksPath .githooks
```

Commitlint also checks every commit that the pull request introduces to `main`. Use a Conventional Commit message for merges into a feature branch, or squash fixup commits before pushing.

## Releases

Release Please prepares the version and changelog in a pull request from Conventional Commits on `main`. Approve the workflow runs on the bot's pull request so the required checks can run. Merging the release pull request creates the GitHub release. The lockfile version selector targets the two workspace crates by name. Its `name.value` field comes from the pinned Release Please TOML parser.
