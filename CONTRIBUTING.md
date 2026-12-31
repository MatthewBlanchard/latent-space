# Contributing to Latent Space

Bug reports are welcome. Include the revision, what you tried and what happened. Remove session files, credentials and private save data before sharing logs.

## Pull requests

Start from the current GitHub `main` in a clean checkout. Substitute your remote name and a descriptive branch name.

```sh
git fetch origin main
git switch -c feature/my-change origin/main --no-track
# Make, test and commit your changes.
git diff --check origin/main...HEAD
git push -u origin HEAD:refs/heads/feature/my-change
gh pr create --base main --head feature/my-change
```

Keep one feature or fix per PR. Use a draft for work in progress. Include test results and describe any gameplay, performance or save impact. For a fork, fetch the upstream repository’s main branch and push the feature branch to your fork.

GitHub requires a PR and resolved review threads for changes to main. After a merge, update a clean local main with `git pull --ff-only`.

## Testing

To test a change, run `cargo test --locked --all-features` in a development shell without Steam release variables.

With the Linux client built, Node 24 and Python 3 can run `node tests/desktop.mjs` to check SDK export, a complete trip and restart recovery.

The [design notes](docs/design.md) cover proposed mechanics and performance targets. See the [benchmark history](docs/benchmarks.md) for workloads and the [Steam build notes](docs/steam.md) for distribution details.
