# 0xin — memory index

One line per note; open the file for the full fact. Verify before asserting.

- [env-and-toolchain](env-and-toolchain.md) — pinned versions, pkg-config names, include dirs, test clients.
- [running-and-verifying](running-and-verifying.md) — `cargo nested`, screenshot+log checks, and scripted headless runs (injected keys/pointer, border-colour screenshots).
- [architecture](architecture.md) — historical (Stage 2): the Rust / C-shim split, since replaced by all-Rust (see docs/architecture.md).
- [signals-and-spawning](signals-and-spawning.md) — SIG_IGN and the blocked mask survive exec; every spawn must reset child signals (pre_exec) or clients break subtly.
