# Releasing

A release is a portable zip (`wyndow.exe`, `LICENSE`, `README.md`, `config.example.yaml`), unsigned. `.github/workflows/release.yml` builds it, publishes the GitHub release and submits it to [winget](https://github.com/microsoft/winget-pkgs).

## Once, before the first release

1. The repository must be public: winget downloads the zip from the release.
2. Fork [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) to the maintainer's account.
3. Create a **classic** personal access token with the `public_repo` scope and add it to this repository as the Actions secret `WINGET_TOKEN`. Without it the release is published and winget is skipped.
4. Turn on **private vulnerability reporting** (Settings, Code security), which `SECURITY.md` points to.

## Each release

1. Set `version` under `[workspace.package]` in `Cargo.toml`, run `cargo build` to update `Cargo.lock`, and move the changelog's "Unreleased" notes under the version.
2. Merge to `main` and wait for CI.
3. Optionally, run the **Release** workflow by hand: it builds the zip and validates the manifests without publishing.
4. Tag and push:

   ```
   git tag v<version>
   git push origin v<version>
   ```

5. Follow the pull request the workflow opens on `winget-pkgs`. The first one is reviewed by hand and asks you to accept Microsoft's contributor agreement.
6. After the first one is merged, add `winget install fmgoliveira.Wyndow` to the README's Install section.

Wyndow must be closed before `winget upgrade`, since a running program cannot be replaced.

## Manifests

The templates are in `packaging/winget/`; the workflow fills in the version, license and hash. To check them locally:

```
./packaging/winget/fill.ps1 -Version 0.0.0 -Sha256 ("0" * 64) -License MIT -Out target/winget
winget validate --manifest target/winget
```
