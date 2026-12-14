---
type: topic-doc
area: duckdb
visibility: public
last_memory_sync: 2026-12-14T17:32:08.714857+00:00
---

# Duckdb

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The offline extractor reads a frozen legacy catalog and writes a checked archive for graph migration.

**Verification.** Compare the source digest with the backup and inspect archive counts before importing into a fresh destination.

**Failure mode.** An active write-ahead log means the database file alone may omit committed changes.

[`tools/offline-memory-extract/extract.py`](../tools/offline-memory-extract/extract.py)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
