# Performance and scaling

## Memory

Input is streamed: only one row is held at a time, whatever the input size. Kept in memory,
because later rows may need it:

- each client's `available`, `held` and `locked` (at most 65,536 clients);
- each accepted deposit's ID, client, amount and dispute state (24 bytes plus hash-table slack),
  for disputes;
- each accepted withdrawal's ID (4 bytes plus slack), to refuse reuse.

## Benchmark

Measured with `scripts/benchmark.sh` on an i7-1165G7 (8 threads, 15 GB):

| Rows | CSV size | Time | Peak memory |
| --- | --- | --- | --- |
| 1,000,000 | 34 MB | 0.6 s | 47 MiB |
| 30,000,000 | 1.03 GB | 19.5 s | 1.29 GB |

The peak comes from the deposit table briefly holding two copies of itself while it grows.

### Multi-threading?
As a proof-of-concept a quick, unreviewed, experiment in this repo on the branch /chunked-experiment shows benchmark times can be cut in half
by parsing input in parallel in chunks.

## The full ID range

The whole `u32` ID range is about 4.3 billion transactions, or 100–140 GB of CSV. That much could
be piped in, but remembering every deposit for possible disputes would need about 215 GB in a
hash map, and about 45 GB even packed perfectly. No in-memory design fits; it would need an
on-disk store. IDs anywhere in the `u32` range work, because they go in a hash map rather than an
array indexed by ID.

## Concurrent streams

The requirements ask how this would cope with CSVs arriving on thousands of TCP streams. It is not
built, to avoid building for an unknown need, but was considered:

- If streams are independent (IDs may repeat across streams), each connection gets its own
  `TransactionReader` (it takes any `Read`, a socket included) and its own `Engine`. Memory is
  then per stream, bounded by that stream's deposits.
- If streams share accounts and IDs, they need one ledger: for example, one owner per group of
  clients (an actor) fed through channels, or a shared store with per-account locking. The order
  of rows across streams would also need defining; only order within a file is given.

Which case applies is not stated, so neither is built.
