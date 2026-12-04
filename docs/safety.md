# Safety

- No `unsafe`, `RefCell` or shared mutable state. Nothing panics on bad input.
- Hash maps keep the standard library's SipHash, which resists hash-flooding attacks with
  crafted IDs. A faster hasher would give that up.
- The program writes no files: it reads the input and writes to stdout. `> accounts.csv`
  overwrites through the shell, as the required interface does, so no overwrite protection is
  added; the program could not add any. The benchmark script writes only a `mktemp` file, which
  it deletes.
- Four direct dependencies, `rust_decimal` with its default features off. `cargo audit` runs in
  CI and reports no advisories.
