# Building Talaria

Install stable Rust. Talaria builds for Windows.

## Windows

In Visual Studio Build Tools, install the **Desktop development with C++**
workload and a Windows SDK. Open the x64 Developer Command Prompt.

```cmd
cargo build --manifest-path apps/linows/Cargo.toml --locked --release
```

From a regular command prompt, you can use
`scripts\windows\with-vcvars.bat` before the Cargo command. Set `VCVARSALL`
to the path to `vcvarsall.bat` if you installed the tools in another location.

The executable is `apps\linows\target\release\talaria.exe`. To build an
installer, install NSIS and run the following command from the repository root.

```cmd
makensis /DVERSION=0.1.0 /DBINARY=apps\linows\target\release\talaria.exe packaging\windows\look.nsi
```

## Development builds

Build without `--release` to get a debug executable. Debug builds use
`config.dev` and `talaria.dev.db` under the [data directory](../../README.md#data).

## Branch builds on GitHub

The **Build Branch** workflow builds a release `talaria.exe` from any pushed
branch, tag or commit. It keeps the executable as an Actions artifact for
7 days and does not publish a release.

```sh
gh workflow run build-branch.yml --ref main -f ref=my-branch
gh run download <run-id> --name windows-exe --dir <folder>
```

The artifact also holds `SHA256SUMS` and the built `COMMIT`.

## Release packages

Pushing a SemVer tag such as `v0.1.0` runs the Windows release workflow. It attaches the installer and SHA-256 checksums to the tagged
GitHub release. GitHub provides source archives for the same tag.

A manual workflow run builds downloadable Actions artifacts. Select
**Attach to the existing release** to add the artifacts to a release that
already exists for that version.

Windows installers build without signing secrets. To sign an installer,
configure `WINDOWS_PFX_BASE64` and `WINDOWS_PFX_PASSWORD` in GitHub Actions.
The Windows release build uses this GitHub repository
for update checks.
