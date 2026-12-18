# Homebrew on macOS

The repository doubles as a tap. Homebrew builds both binaries from the tap's
committed `master` branch using the locked Cargo dependencies. For a private
checkout, configure GitHub SSH access first.

```sh
brew tap timwedde/kestrel git@github.com:timwedde/kestrel.git
brew install --HEAD timwedde/kestrel/kestrel
brew test timwedde/kestrel/kestrel
sudo brew services start timwedde/kestrel/kestrel
```

For a local build, replace the first command with
`brew tap timwedde/kestrel "$PWD"` from the repository root. This clones the
local repository. Uncommitted edits are excluded.

The daemon runs as root at boot and keeps state under
`/Library/Application Support/Kestrel`. Run `kestrel` as a regular macOS admin
user. To update, stop the service with `sudo brew services stop timwedde/kestrel/kestrel`,
run `brew update` and `brew upgrade --fetch-HEAD timwedde/kestrel/kestrel`,
then start it again.

## Tagged releases

Bump the package version in Cargo.toml and Cargo.lock, commit both, and push
that commit and its matching `vX.Y.Z` tag to origin. CI tests and builds both
binaries on macOS and attaches a source formula pinned to the tested commit
to the GitHub release. The release inherits repository visibility. No separate
tap credentials or signing secrets are needed.

For a pinned install instead of HEAD, use a local tap. Set `tag` to an existing
release and authenticate GitHub CLI and Git over SSH with repository access.

```sh
tag=v0.1.0
brew tap-new local/kestrel
gh release download "$tag" --repo timwedde/kestrel --pattern kestrel.rb \
  --dir "$(brew --repository local/kestrel)/Formula"
brew install local/kestrel/kestrel
sudo brew services start local/kestrel/kestrel
```

For subsequent releases, repeat the download with `--clobber` and run
`brew upgrade local/kestrel/kestrel` while the service is stopped.
