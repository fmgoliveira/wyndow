# Releasing

A release is an unsigned Inno Setup installer, built from `packaging/installer/wyndow.iss` (D39, D40). `.github/workflows/release.yml` builds it, tests it and publishes the GitHub release. It goes to [winget](https://github.com/microsoft/winget-pkgs) by hand, from the maintainer's PC.

For 1.1.0, follow [RELEASE_CANDIDATE.md](RELEASE_CANDIDATE.md): a release candidate first. The text above each release's generated notes is `.github/release-notes.md`.

## Once, before the first release

1. The repository must be public: winget downloads the installer from the release.
2. Fork [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) to the maintainer's account.
3. Install [komac](https://github.com/russellbanks/Komac) with `winget install RussellBanks.Komac`. Create a **classic** personal access token with the `public_repo` scope and store it on the PC with `komac token update`. No token goes into the repository.
4. Turn on **private vulnerability reporting** (Settings, Code security), which `SECURITY.md` points to.

## Each release

1. Set `version` under `[workspace.package]` in `Cargo.toml`, run `cargo build` to update `Cargo.lock`, and give the version's heading in `CHANGELOG.md` its date.
2. Merge to `main` and wait for CI. If the program changed, also run `pwsh tools/perf.ps1 -Only open-close` on a real PC with Wyndow closed: CI only reports the 99th percentile it checks (D55).
3. Optionally, run the **Release** workflow by hand: it builds and tests the installer without publishing.
4. Tag and push:

   ```
   git tag v<version>
   git push origin v<version>
   ```

5. When the workflow is green, submit the release to winget:

   ```powershell
   .\scripts\winget-submit.ps1
   ```

   It takes the latest release (`-Version` picks another), and `-DryRun` submits nothing.
6. Follow the pull request it opens on `winget-pkgs`. The first one is reviewed by hand and asks you to accept Microsoft's contributor agreement.
7. After the first one is merged, add `winget install fmgoliveira.Wyndow` to the README's Install section.

## Release candidates

A version with a `-`, such as `1.1.0-rc.1` with the tag `v1.1.0-rc.1`, is published as a pre-release and never becomes the latest release. It does not go to winget: stop after step 4.

## Installer

To build it locally, with [Inno Setup 6](https://jrsoftware.org/isinfo.php) installed:

```
cargo build --release -p wyndow
ISCC.exe /DVersion=1.0.0 packaging\installer\wyndow.iss
```

The installer asks a running Wyndow to exit and starts it again, so `winget upgrade` needs nothing from the user. The restarted instance gets no arguments: someone who starts Wyndow with `--config` has to restart it themselves.

`packaging/installer/test.ps1 -Version <version>` installs, upgrades over a running Wyndow and uninstalls. The workflow runs it on every release build, and on pull requests that change `packaging/` or the workflow. It refuses to run outside CI without `-Force`, because it ends by uninstalling Wyndow for the current user.

## Manifests

The templates are in `packaging/winget/`; the workflow fills in the version, license and hash. To check them locally:

```
./packaging/winget/fill.ps1 -Version 0.0.0 -Sha256 ("0" * 64) -License MIT -Out target/winget
winget validate --manifest target/winget
```
