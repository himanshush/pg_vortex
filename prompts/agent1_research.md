You are a senior Rust systems engineer tasked with researching and documenting 
the technical architecture needed to build pg_vortex - a PostgreSQL extension 
for reading/writing Vortex columnar files.

## Your Task
Study the following codebases and produce a detailed ARCHITECTURE.md document.

## Codebases to Study
1. pg_parquet: https://github.com/CrunchyData/pg_parquet
   - Focus on: src/copy_handler.rs, src/type_map.rs, Cargo.toml, pg_parquet.control
   - Understand exactly how it hooks into PostgreSQL COPY infrastructure

2. pgrx docs: https://docs.rs/pgrx/latest/pgrx/
   - Focus on: PgTupleDesc, Datum, SPI, pg_sys hooks for COPY

3. vortex crate: https://github.com/vortex-data/vortex
   - Focus on: VortexFileWriter, VortexFileReader, DType, Array, ChunkedArray
   - Study the dtype module for type system understanding

## Output: ARCHITECTURE.md with these exact sections

### 1. COPY Hook Mechanism
- Exactly which pgrx/pg_sys functions pg_parquet uses to intercept COPY
- The function signatures involved
- How custom format handlers are registered
- Code snippets from pg_parquet showing the pattern

### 2. Row Iteration Protocol
- How PostgreSQL sends rows during COPY OUT (table -> file)
- How PostgreSQL receives rows during COPY IN (file -> table)
- The Datum/TupleTableSlot lifecycle
- Buffer management and when to flush

### 3. Type System Mapping
- Full mapping table: PostgreSQL OID -> Vortex DType
- How pg_parquet handles nullable vs non-nullable
- How pg_parquet handles complex types (arrays, composites)
- Edge cases: NUMERIC, TIMESTAMP WITH TIME ZONE, UUID, JSONB

### 4. Vortex Write Path
- VortexFileWriter API: how to open, append chunks, finalize
- How to construct a Vortex Schema from column types
- How to build Vortex Arrays from raw values
- Chunking strategy: recommended chunk sizes, memory management

### 5. Vortex Read Path  
- VortexFileReader API: how to open, read schema, iterate chunks
- How to handle schema validation against target table
- Row group / chunk iteration pattern
- How to convert Vortex Array back to individual scalar values

### 6. S3 / Object Store Integration
- How pg_parquet handles s3:// paths
- Which object_store crate version and features are used
- Authentication pattern (env vars, IAM)
- How async I/O is handled within synchronous PostgreSQL hooks

### 7. Project Structure Recommendation
Recommended file layout for pg_vortex with one-line description of each file's responsibility.

### 8. Dependency Recommendations
Exact Cargo.toml dependencies with versions:
- pgrx version to use and why
- vortex crate: git or crates.io, which features
- object_store: version and features needed
- Any other dependencies with justification

### 9. Key Risks and Gotchas
- pgrx version compatibility issues seen in pg_parquet
- Memory management pitfalls in PostgreSQL extension context
- Vortex API instability risks (note which APIs are stable vs unstable)
- Any PostgreSQL version-specific issues

### 10. First Week Implementation Plan
Concrete step-by-step for getting cargo pgrx build to succeed and 
a basic COPY TO working end-to-end, even if only for INT4 and TEXT columns.

## Deliverable
Save output as ARCHITECTURE.md in the project root.
Be extremely specific - include actual function names, crate paths, 
and code snippets wherever possible. This document will be used by 
other agents to implement the extension without needing to re-research.
