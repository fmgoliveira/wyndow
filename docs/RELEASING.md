# Releasing

A release is an unsigned Inno Setup installer, built from `packaging/installer/wyndow.iss` (D39, D40). `.github/workflows/release.yml` builds it, publishes the GitHub release and submits it to [winget](https://github.com/microsoft/winget-pkgs).

## Once, before the first release

1. The repository must be public: winget downloads the installer from the release.
2. Fork [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) to the maintainer's account.
3. Create a **classic** personal access token with the `public_repo` scope and add it to this repository as the Actions secret `WINGET_TOKEN`. Without it the release is published and winget is skipped.
4. Turn on **private vulnerability reporting** (Settings, Code security), which `SECURITY.md` points to.

## Each release

1. Set `version` under `[workspace.package]` in `Cargo.toml`, run `cargo build` to update `Cargo.lock`, and give the version's heading in `CHANGELOG.md` its date. For 0.1.0 the version is already set.
2. Merge to `main` and wait for CI.
3. Optionally, run the **Release** workflow by hand: it builds the installer and validates the manifests without publishing.
4. Tag and push:

   ```
   git tag v<version>
   git push origin v<version>
   ```

5. Follow the pull request the workflow opens on `winget-pkgs`. The first one is reviewed by hand and asks you to accept Microsoft's contributor agreement.
6. After the first one is merged, add `winget install fmgoliveira.Wyndow` to the README's Install section.

The installer asks a running Wyndow to exit and starts it again, so `winget upgrade` needs nothing from the user. The restarted instance gets no arguments: someone who starts Wyndow with `--config` has to restart it themselves.

## Submitting by hand

Instead of the `WINGET_TOKEN` secret, a published release can be submitted from your PC with [komac](https://github.com/russellbanks/Komac). Store a token once with `komac token update`, then:

```powershell
.\scripts\winget-submit.ps1
```

It takes the latest release (`-Version` picks another), and `-DryRun` submits nothing. Do not use both routes for one version: that opens two pull requests.

## Installer

To build it locally, with [Inno Setup 6](https://jrsoftware.org/isinfo.php) installed:

```
cargo build --release -p wyndow
ISCC.exe /DVersion=0.1.0 packaging\installer\wyndow.iss
```

Before the first release, try on a real PC what CI cannot: install, upgrade over a running Wyndow, and uninstall.

## Manifests

The templates are in `packaging/winget/`; the workflow fills in the version, license and hash. To check them locally:

```
./packaging/winget/fill.ps1 -Version 0.0.0 -Sha256 ("0" * 64) -License MIT -Out target/winget
winget validate --manifest target/winget
```
