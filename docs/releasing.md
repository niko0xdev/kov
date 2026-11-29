# Releasing Kov

Kov uses annotated or GitHub release tags to identify the source for each binary release. The installer on each tag uses binaries and checksums from that same tag. The README points users at GitHub's latest release.

## First public launch

1. Review the history, all branches and tags, commit email addresses, issues, pull request discussions, Actions logs, and release assets for information that can be shared publicly. Run `gitleaks git --log-opts='--all' --redact` from a checkout with the published refs fetched. Verify the right to publish project code, fixtures, and bundled assets under the stated licence. [GitHub visibility changes](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/managing-repository-settings/setting-repository-visibility)
2. Review open RustSec findings with `cargo audit`. For a finding limited to a build configuration, record why the release build is unaffected or apply the upstream remediation. Review the licence notices required by the dependencies compiled into the binaries before making those binaries publicly available.
3. Confirm that the [latest release](https://github.com/niko0xdev/kov100x/releases/latest) has the installer, both native binaries, and matching checksums. Review the [community guidelines](../CODE_OF_CONDUCT.md), [contribution guide](../CONTRIBUTING.md), and [security policy](../SECURITY.md).
4. Once the owner approves publication, change repository visibility to **Public** in **Settings → General → Danger Zone**. Enable [private vulnerability reporting](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/configure-vulnerability-reporting/configure-for-a-repository). Verify that the reporting form opens without submitting a report.
5. Run the CI workflow on public `main` using `gh workflow run ci.yml --ref main`. After the Linux and macOS jobs pass, set the `main` branch ruleset to require those checks and prevent force pushes. The workflow runs on public repositories. Kov's [protected CI example](../integrations/github/README.md) requires separate wiring.
6. Verify public access from an unauthenticated session. Open the README, clone the repository over HTTPS, and run the installation command with no GitHub session or token. Test each supported binary on its native platform and check that all four agent setup commands discover the expected skill files.

Fetch the installer before running it so a failed download stops the smoke test. From a clean test account:

```sh
curl -fsSL https://github.com/niko0xdev/kov100x/releases/latest/download/setup.sh -o ./setup.sh &&
  bash ./setup.sh claude &&
  "$HOME/.local/bin/kov" --version
```

Repeat with `codex`, `agy`, and `pi`. Start a fresh session in each agent and check that the Kov skill is available.

## Prepare a release

1. Review the change since the previous release. Update the Kov package version, any versioned bundled plugin manifests, and the release tag used by `setup.sh` together. Keep `Cargo.lock` consistent with `Cargo.toml`.
2. From the exact intended source revision, run `cargo test --locked` and `bash scripts/package-binary.sh` on macOS ARM64 and Linux x86-64. Record each platform, the source revision, and the SHA-256 result.
3. Create a draft GitHub release for that revision and attach `setup.sh`, `kov-macos-arm64`, `kov-linux-x86_64`, and both `.sha256` files. Include the applicable licence notices and describe user-visible changes and platform limitations in the release notes.
4. Download all draft assets with a maintainer account and verify their checksums against the native build outputs. Publish the release and mark it latest when it is ready for the README installer.
5. Check that `releases/latest/download/setup.sh` resolves to the intended release. Run the installer in a clean account and verify `kov --version`, `kov setup`, and skill discovery. Keep older tagged installers and binaries available for users who need a previous version.

This process follows the staged tagging and release checks used by [ripgrep](https://github.com/BurntSushi/ripgrep/blob/master/RELEASE-CHECKLIST.md), adapted to Kov's native packages.
