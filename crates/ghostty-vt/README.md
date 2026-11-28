# ghostty-vt

Ghostty's terminal engine, [libghostty-vt](https://lib.ghostty.org/vt/1.0.2/) 1.0.2, behind a small safe
API: a terminal, its limits, what to draw, and keys, mouse, paste and selection. It draws nothing,
starts no shell and reads no settings. All `unsafe` code is in this crate. It is for macOS; on any
other system it is empty and downloads nothing.

## The library

`build.rs` links Ghostty's own signed release and nothing else. `build/archive.rs` pins one URL and
one SHA-256. The build downloads that archive (16 MB) into Cargo's output folder, checks the hash
and links the slice for the target. There is no fallback source or version: any mismatch fails the
build and says what to do. Zig is not needed.

For a build without the network, put `ghostty-vt-1.0.2.xcframework.zip` in a folder and set
`GHOSTTY_VT_DIR` to it. The hash is checked all the same, and the network is never used.

## Moving to another release

Ghostty fixes memory-safety bugs in its releases, so follow
[its advisories](https://github.com/ghostty-org/ghostty/security/advisories).

1. Read the release notes. Download the archive and its `.minisig` from
   `https://release.files.ghostty.org/libghostty-vt/<version>/`.
2. Check the signature with the key that `SIGNING_KEY` in `build/archive.rs` names. The build does
   not check signatures, so this step is what makes the pinned hash trustworthy:

   ```sh
   minisign -V -P RWQlAjJC23149WL2sEpT/l0QKy7hMIFhYdQOFy0Z7z7PbneUgvlsnYcV -m <archive>
   ```

3. Change `URL`, `FILE_NAME` and `SHA256` in `build/archive.rs`, and the version in
   `tests/terminal.rs` and above.
4. Regenerate the bindings, which come from the headers inside the pinned archive:

   ```sh
   cargo run -p ghostty-vt --features generate --example generate_bindings
   cargo fmt -p ghostty-vt
   ```

   The header of `src/bindings.rs` records the archive and hash. When the wrapper no longer builds
   with them, reduce `src/lib.rs` to its first attribute while generating.
5. Read new options in `terminal.h` for anything a program could turn on, and set it in
   `src/limits.rs`.
6. Update [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) from the release's
   `deps/libghostty-vt-third-party.json`.

## Memory

Scrollback is bounded by bytes. Above `MEMORY_CEILING` the history is dropped, to limit the memory a
program's output can hold. The visible rows stay, so it is not a hard cap.
