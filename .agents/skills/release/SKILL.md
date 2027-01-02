---
name: release
description: Validate with Nix, compute the next semantic version, tag in Git, and push. Use when cutting a new release.
---

# Release

Execute a gated release workflow. Never tag or push a failing build.

**Repo specifics:** the Vundabar Android + server contract — manifest bump list, release
APK signing (`.nix-state/release/`, `publish-mobile-release`), artifact layout, server smoke
test, and tag-move policy — is in [`AGENTS.md` §4](../../../AGENTS.md). Follow it together
with this generic workflow.

## Workflow

1. **Version Calculation**
   - Fetch the latest Git tag (`git describe --tags --abbrev=0`).
   - If the user explicitly specifies a version, use that exact value.
   - Otherwise, increment the patch version by `0.0.1`.
   - **Rollover rule:** When the patch digit is `9` (`*.*.9`), roll over to the next minor version and reset patch to `0` (e.g., `0.8.9` → `0.9.0`, `1.2.9` → `1.3.0`).

2. **Manifest Version Sync**
   - If the repository declares a package version in a manifest (e.g., `Cargo.toml` `[workspace.package].version` or `[package].version` + `Cargo.lock`, `package.json`, `pyproject.toml`), update it to `<version>` and sync its lockfile so Nix/runtime package metadata matches the Git tag.
   - Commit the version bump (`chore(release): bump version to <version>`) before running the build gate.

3. **Build Gate (Nix)**
   - Run the project's Nix build (`nix build` or `nix flake check`).
   - If the build fails, stop immediately, report the failure, and do **not** tag or push.
   - Proceed only when the build succeeds cleanly.

4. **Release Title**
   - If the user provides a title, use it verbatim.
   - Otherwise, inspect commits since the last tag (`git log <last-tag>..HEAD --oneline`) and generate a short, technical phrase summarizing the changes (e.g., `stabilize flake overlay and add cache invalidation`).

5. **Tag & Push**
   - Create an annotated tag: `git tag -a v<version> -m "<title>"`.
   - Push commits and tags to every configured remote (e.g., `origin` and `github`): `git push <remote> master v<version>` and confirm with `git ls-remote --tags <remote> v<version>`.

6. **Publish Binary Assets to GitHub Releases**
   - Do **not** commit binary release artifacts (e.g., `.apk`, `.sha256`) into `.git`.
   - After the `v<version>` tag is pushed, verify `sha256sum -c` on the signed binary and publish it to GitHub Releases (prefer installed `gh`, or run via `nix shell nixpkgs#gh -c gh ...`):
     ```sh
     gh release create v<version> \
       releases/vundabar-mobile-v<version>-universal-release.apk \
       releases/vundabar-mobile-v<version>-universal-release.apk.sha256 \
       --repo rPlakama/Vundabar \
       --title "v<version>" \
       --notes "<title>"
     ```
   - For a rebuilt/moved tag (`fix(release)`), upload with `gh release upload v<version> ... --clobber` (or recreate the release assets) so the GitHub Release always matches the moved tag.
   - Verify the uploaded release URL with `gh release view v<version>`, then remove the scratch `releases/` directory.
   - Report the final version, tag message, push status, and GitHub Release URL.
