# Releasing

GitHub Actions publishes a release whenever a semantic-version tag such as
`v0.1.0` is pushed. The tag version must match `workspace.package.version` in
the root `Cargo.toml`.

Before tagging a release:

1. Update the workspace version and `Cargo.lock` when the version changes.
2. Move the relevant entries in `CHANGELOG.md` under a dated version heading.
3. Run `bash tools/download_nnue.sh`, `cargo fmt --all -- --check`, and
   `cargo test --locked`.
4. Push the release commit to `main`, then create and push an annotated tag.

Example:

```bash
git tag -a v0.1.0 -m "Release v0.1.0"
git push origin main
git push origin v0.1.0
```

The release workflow builds and publishes:

- a statically linked Linux x86_64 package;
- a Windows x86_64 package;
- a macOS universal package for Intel and Apple Silicon;
- a `SHA256SUMS` file covering all archives.

Each package includes the UCCI executable, the verified NNUE network, project
documentation, and license notices. GitHub Pages is deployed independently on
every push to `main` by `.github/workflows/pages.yml`.
