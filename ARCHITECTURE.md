# pg_vortex Architecture

> **Status**: Design document — pre-implementation reference for agents building the extension.
> **Date**: 2026-02-18
> **Modelled after**: CrunchyData/pg_parquet (pgrx + object_store pattern)
> **Target format**: Vortex columnar file format (vortex-data/vortex)

---

## Table of Contents

1. [COPY Hook Mechanism](#1-copy-hook-mechanism)
2. [Row Iteration Protocol](#2-row-iteration-protocol)
3. [Type System Mapping](#3-type-system-mapping)
4. [Vortex Write Path](#4-vortex-write-path)
5. [Vortex Read Path](#5-vortex-read-path)
6. [S3 / Object Store Integration](#6-s3--object-store-integration)
7. [Project Structure Recommendation](#7-project-structure-recommendation)
8. [Dependency Recommendations](#8-dependency-recommendations)
9. [Key Risks and Gotchas](#9-key-risks-and-gotchas)
10. [First Week Implementation Plan](#10-first-week-implementation-plan)

---

## 1. COPY Hook Mechanism

### Overview

PostgreSQL does not expose a plugin registration API for custom COPY formats in stable releases as of PG17. Instead, pg_parquet (and therefore pg_vortex) intercepts COPY at the **utility-command level** using the `ProcessUtility_hook` global variable, then replaces the normal COPY execution with its own implementation when it detects `format 'vortex'`.

### The Hook: `ProcessUtility_hook`

PostgreSQL defines a global C function pointer:

```c
/* src/include/tcop/utility.h */
typedef void (*ProcessUtility_hook_type)(
    PlannedStmt *pstmt,
    const char  *queryString,
    bool         readOnlyTree,
    ProcessUtilityContext context,
    ParamListInfo params,
    QueryEnvironment *queryEnv,
    DestReceiver *dest,
    QueryCompletion *qc
);

extern PGDLLIMPORT ProcessUtility_hook_type ProcessUtility_hook;
```

Every utility statement — `COPY`, `CREATE TABLE`, `VACUUM`, etc. — passes through `ProcessUtility()`. When `ProcessUtility_hook` is non-NULL PostgreSQL calls it instead of (or before) the default handler.

**COPY specifically**: `COPY ... WITH (format 'parquet')` reaches `ProcessUtility_hook` with `pstmt->utilityStmt` being a `CopyStmt` node. The extension inspects the options list for `format = 'parquet'` (or `format = 'vortex'` for pg_vortex). If found, it takes over completely; otherwise it chains to the next hook.

### Hook Registration in pgrx

pgrx exposes `pg_sys::ProcessUtility_hook` as a raw mutable static. The idiomatic pgrx pattern (used by pg_parquet) is:

```rust
// src/lib.rs
use pgrx::prelude::*;

// Store any previously-installed hook so we can chain it.
static mut PREV_PROCESS_UTILITY_HOOK: pg_sys::ProcessUtility_hook_type = None;

#[pg_guard]
pub unsafe extern "C-unwind" fn vortex_process_utility(
    pstmt: *mut pg_sys::PlannedStmt,
    query_string: *const std::os::raw::c_char,
    read_only_tree: bool,
    context: pg_sys::ProcessUtilityContext,
    params: pg_sys::ParamListInfo,
    query_env: *mut pg_sys::QueryEnvironment,
    dest: *mut pg_sys::DestReceiver,
    qc: *mut pg_sys::QueryCompletion,
) {
    // Inspect pstmt->utilityStmt. If it is a CopyStmt and format=='vortex',
    // handle it ourselves. Otherwise, chain to PREV hook or standard handler.
    let utility_stmt = (*pstmt).utilityStmt;
    if !utility_stmt.is_null()
        && (*utility_stmt).type_ == pg_sys::NodeTag::T_CopyStmt
    {
        let copy_stmt = utility_stmt as *mut pg_sys::CopyStmt;
        if copy_stmt_has_vortex_format(copy_stmt) {
            handle_vortex_copy(copy_stmt);
            return;
        }
    }

    // Chain: call the previously-installed hook or the built-in handler.
    if let Some(prev) = PREV_PROCESS_UTILITY_HOOK {
        prev(pstmt, query_string, read_only_tree, context, params, query_env, dest, qc);
    } else {
        pg_sys::standard_ProcessUtility(
            pstmt, query_string, read_only_tree, context, params, query_env, dest, qc,
        );
    }
}

// Called once when the shared library is loaded.
// <!-- reviewed: _PG_init must NOT be unsafe; must use extern "C-unwind"; must check shared_preload_libraries -->
#[pg_guard]
#[no_mangle]
pub extern "C-unwind" fn _PG_init() {
    // Guard: this extension installs a ProcessUtility_hook and must be loaded
    // via shared_preload_libraries. Loading it at runtime via LOAD works only
    // for the current session and is not recommended for production.
    if !unsafe { pgrx::pg_sys::process_shared_preload_libraries_in_progress } {
        panic!("pg_vortex must be loaded via shared_preload_libraries. \
                Add 'pg_vortex' to shared_preload_libraries in postgresql.conf and restart.");
    }
    unsafe {
        PREV_PROCESS_UTILITY_HOOK = pg_sys::ProcessUtility_hook;
        pg_sys::ProcessUtility_hook = Some(vortex_process_utility);
    }
}
```

**Key points from pg_parquet source**:
- `_PG_init` is the standard PostgreSQL extension entry point, invoked on `LOAD` or at server start when the library is in `shared_preload_libraries`.
- The `#[pg_guard]` attribute wraps the function body in a Rust `catch_unwind`, translating Rust panics into PostgreSQL `ERROR` longjmps so they do not corrupt server state.
- The previous hook is always saved and called at the end of the chain — this is mandatory for composability with other extensions (e.g., `pg_audit`).
- pg_parquet exposes a GUC `pg_parquet.enable_copy_hooks` (boolean, default `on`) so DBAs can disable the hook without unloading the extension. pg_vortex should mirror this with `pg_vortex.enable_copy_hooks`.

### Detecting the Format Option

A `CopyStmt` carries a `List *options` of `DefElem` nodes. To find the format:

```rust
unsafe fn copy_stmt_has_vortex_format(copy_stmt: *mut pg_sys::CopyStmt) -> bool {
    let options = (*copy_stmt).options; // *mut pg_sys::List
    // Iterate DefElem nodes looking for defname=="format" and defarg=="vortex"
    // Use pg_sys::list_nth / pgrx::iter_list helpers.
    false // placeholder
}
```

### What Happens After Interception

Once the extension owns the COPY statement it must:

1. Resolve the target relation (for COPY FROM) or source query (for COPY TO).
2. Open or create the Vortex file on the object store.
3. Drive row production/consumption entirely itself — PostgreSQL's normal COPY pipeline is bypassed.

The extension uses `pg_sys::SPI_connect` / `SPI_finish` (or `pgrx::Spi`) to execute the source query for COPY TO, and `pg_sys::table_open` + heap insert infrastructure for COPY FROM.

---

## 2. Row Iteration Protocol

### COPY TO (table/query → Vortex file)

The flow when the extension handles `COPY (SELECT ...) TO '/path/file.vortex' WITH (format 'vortex')`:

```
ProcessUtility_hook
  └─ handle_vortex_copy_to()
       ├─ SPI_connect()
       ├─ SPI_execute(query, readonly=true, 0)  // returns SPI_OK_SELECT
       ├─ for each SPI_tuptable row:
       │    ├─ tuple = SPI_tuptable->vals[i]
       │    ├─ tupdesc = SPI_tuptable->tupdesc  // PgTupleDesc
       │    ├─ for each attribute j in tupdesc:
       │    │    ├─ datum = SPI_getbinval(tuple, tupdesc, j+1, &isnull)
       │    │    └─ append datum to column buffer[j]
       │    └─ if buffer rows >= CHUNK_SIZE: flush chunk to VortexWriter
       ├─ flush final partial chunk
       ├─ VortexWriter.finalize()
       └─ SPI_finish()
```

**Key pgrx / pg_sys types**:

| Type | pgrx wrapper | Purpose |
|------|-------------|---------|
| `pg_sys::HeapTuple` | raw pointer | One row from SPI result or heap scan |
| `pg_sys::TupleDesc` | `pgrx::PgTupleDesc` | Column metadata: names, OIDs, nullable |
| `pg_sys::Datum` | `pgrx::pg_sys::Datum` | Opaque value (may be by-value or pointer) |
| `pg_sys::SPITupleTable` | accessed via `SPI_tuptable` | The result set from an SPI query |

**Extracting a Datum from a heap tuple**:

```rust
// isnull receives whether the column is NULL
let mut isnull: bool = false;
let datum: pg_sys::Datum = pg_sys::SPI_getbinval(
    heap_tuple,   // *mut pg_sys::HeapTupleData
    tuple_desc,   // *mut pg_sys::TupleDescData
    attnum,       // 1-based attribute number (i32)
    &mut isnull as *mut bool,
);
```

For a table scan without SPI (large tables, streaming):

```rust
// Open the relation and create a scan
let rel = pg_sys::table_open(relid, pg_sys::AccessShareLock as i32);
let scan = pg_sys::table_beginscan(rel, snapshot, 0, std::ptr::null_mut());
let slot = pg_sys::MakeTupleTableSlot(tupdesc, &pg_sys::TTSOpsHeapTuple);

loop {
    let got = pg_sys::table_scan_getnextslot(scan, pg_sys::ForwardScanDirection, slot);
    if !got { break; }
    // slot_getattr extracts a single attribute
    let datum = pg_sys::slot_getattr(slot, attnum, &mut isnull);
    // ... buffer datum
}
pg_sys::table_endscan(scan);
pg_sys::table_close(rel, pg_sys::AccessShareLock as i32);
```

### COPY FROM (Vortex file → table)

```
ProcessUtility_hook
  └─ handle_vortex_copy_from()
       ├─ Open VortexFile, read schema, validate against target table
       ├─ Open target relation: table_open(relid, RowExclusiveLock)
       ├─ result_rel = makeResultRelInfo(rel)
       ├─ estate = CreateExecutorState()
       ├─ for each chunk from VortexFileReader:
       │    ├─ for each row in chunk:
       │    │    ├─ build Datum[] + bool[] (isnull) arrays from Vortex scalars
       │    │    ├─ tuple = heap_form_tuple(tupdesc, values, isnull)
       │    │    └─ table_tuple_insert(rel, slot, estate, ...)
       │    └─ CommandCounterIncrement() (every ~1000 rows)
       ├─ table_close(rel, NoLock)
       └─ FreeExecutorState(estate)
```

### Datum Lifecycle and Memory Management

- During COPY TO: Datums extracted from SPI live in `SPI_tuptable`'s memory context. They are valid only until `SPI_finish()` or the next SPI call. **Copy pass-by-reference datums** (text, bytea, numeric, arrays) into Rust-owned buffers before advancing the cursor.
- During COPY FROM: Datums for insertion must live in `CurrentMemoryContext` at the time of `heap_form_tuple`. Use `PgMemoryContexts::CurrentMemoryContext.switch_to(|_| { ... })` to ensure this.
- **Never hold a raw `Datum` pointer across a `SPI_execute` call** — the previous result set's memory context may be freed.

### Flush / Chunk Strategy

- Accumulate rows into column-oriented Rust `Vec<T>` buffers.
- Flush to a Vortex chunk when either:
  - Buffer reaches `CHUNK_ROW_TARGET` rows (recommended: **122_880**, matching common Parquet row group defaults), or
  - Buffer memory exceeds `CHUNK_BYTE_TARGET` (recommended: **128 MiB**).
- After each flush, reset all column buffers and continue scanning.

---

## 3. Type System Mapping

### PostgreSQL OID → Vortex DType Mapping

Vortex DTypes are logical; they define the *domain* of values independent of physical storage encoding. Nullability is a first-class property of every DType in Vortex (unlike Arrow, where it is on the Field, not the type).

```
DType::Primitive(PType::I8,  Nullability::Nullable)   -- smallint (int2) if nullable
DType::Primitive(PType::I16, Nullability::NonNullable) -- smallint NOT NULL
```

| PostgreSQL Type | OID (pg_sys constant) | Vortex DType | Notes |
|---|---|---|---|
| `bool` | `BOOLOID` | `DType::Bool(nullability)` | |
| `int2` / `smallint` | `INT2OID` | `DType::Primitive(PType::I16, n)` | |
| `int4` / `integer` | `INT4OID` | `DType::Primitive(PType::I32, n)` | |
| `int8` / `bigint` | `INT8OID` | `DType::Primitive(PType::I64, n)` | |
| `float4` / `real` | `FLOAT4OID` | `DType::Primitive(PType::F32, n)` | |
| `float8` / `double` | `FLOAT8OID` | `DType::Primitive(PType::F64, n)` | |
| `text` | `TEXTOID` | `DType::Utf8(n)` | |
| `varchar(n)` | `VARCHAROID` | `DType::Utf8(n)` | max-length not enforced in Vortex |
| `bpchar` / `char(n)` | `BPCHAROID` | `DType::Utf8(n)` | trailing spaces preserved |
| `bytea` | `BYTEAOID` | `DType::Binary(n)` | |
| `date` | `DATEOID` | `DType::Extension("vortex.date", DType::Primitive(PType::I32, n))` | days since Unix epoch (note: PG epoch is 2000-01-01, Unix epoch is 1970-01-01; **offset = 10957 days**) |
| `timestamp` | `TIMESTAMPOID` | `DType::Extension("vortex.datetime.timestamp", DType::Primitive(PType::I64, n))` | microseconds since PG epoch; convert to Unix epoch (PG epoch offset = 946684800000000 µs) |
| `timestamptz` | `TIMESTAMPTZOID` | `DType::Extension("vortex.datetime.timestamp", DType::Primitive(PType::I64, n))` | normalized to UTC microseconds since Unix epoch |
| `time` | `TIMEOID` | `DType::Primitive(PType::I64, n)` | microseconds since midnight |
| `timetz` | `TIMETZOID` | `DType::Primitive(PType::I64, n)` | normalize to UTC |
| `interval` | `INTERVALOID` | `DType::Primitive(PType::I64, n)` | microseconds; months component lost — fallback to text |
| `numeric` / `decimal` | `NUMERICOID` | `DType::Decimal(precision, scale, n)` | Extract via `pg_sys::numeric_to_cstring` → parse; or use `DecimalDType` |
| `uuid` | `UUIDOID` | `DType::Extension("vortex.uuid", DType::Binary(n))` | 16-byte fixed binary |
| `json` | `JSONOID` | `DType::Utf8(n)` | stored as UTF-8 text |
| `jsonb` | `JSONBOID` | `DType::Utf8(n)` | serialize to JSON text via `JsonbToCString` |
| `anyarray` / `_type` | `ANYARRAYOID` | `DType::List(Box::new(element_dtype), n)` | recursive element mapping |
| composite type | `RECORDOID` / custom | `DType::Struct(field_names, field_dtypes, n)` | recursive field mapping |
| `oid` | `OIDOID` | `DType::Primitive(PType::U32, n)` | |
| `name` | `NAMEOID` | `DType::Utf8(n)` | 64-byte fixed string in PG |
| `bit(n)` / `varbit` | `BITOID` / `VARBITOID` | `DType::Binary(n)` | pack bits into bytes |
| `geometry` (PostGIS) | custom OID | `DType::Binary(n)` | WKB encoding |
| **fallback** | any unknown OID | `DType::Utf8(n)` | serialize via `OidOutputFunctionCall` |

### Nullability

Vortex carries nullability directly on the DType variant:

```rust
use vortex_dtype::{DType, Nullability, PType};

// Non-nullable integer column
let dtype_int_nn = DType::Primitive(PType::I32, Nullability::NonNullable);

// Nullable text column
let dtype_text_n = DType::Utf8(Nullability::Nullable);
```

Derive nullability from `pg_sys::TupleDescAttr(tupdesc, i).attnotnull`:
- `attnotnull == true`  → `Nullability::NonNullable`
- `attnotnull == false` → `Nullability::Nullable`

### Complex Type Handling

**Arrays** (`int4[]`, `text[][]`, etc.):

PostgreSQL arrays are `pg_sys::ArrayType` structs. Use `pgrx::Array<T>` to iterate elements:

```rust
let pg_array: pgrx::Array<i32> = datum.try_into()?;
// Build a Vortex ListArray from collected elements
let element_dtype = DType::Primitive(PType::I32, Nullability::Nullable);
let list_dtype = DType::List(Box::new(element_dtype), Nullability::Nullable);
```

Multi-dimensional arrays: flatten to 1-D list in the first implementation.

**Composite Types (ROW / custom types)**:

```rust
// Decompose a composite Datum into its constituent attribute Datums
let rec_type = pg_sys::lookup_type_cache(typoid, pg_sys::TYPECACHE_TUPDESC as i32);
let tupdesc = (*rec_type).tupDesc;
let heap_tuple = pg_sys::heap_form_tuple(...);
// Then extract each field with SPI_getbinval / heap_getattr
```

Map each field recursively using the same OID → DType table above.

### Edge Cases

**NUMERIC**: PostgreSQL numeric is variable-precision. Options:
1. Use `DType::Decimal(precision, scale, n)` — requires knowing precision/scale from `pg_sys::numeric_typmod_extract_precision/scale`. Lossy if typmod is -1 (unconstrained).
2. Fallback: serialize to text via `numeric_out()`, store as `DType::Utf8`.
3. Recommended: detect typmod; use Decimal if available, Utf8 otherwise.

**TIMESTAMP WITH TIME ZONE**: PostgreSQL stores `timestamptz` as microseconds since 2000-01-01 00:00:00 UTC (despite the name, it is always UTC internally). Conversion to Unix epoch:
```rust
// PG epoch offset in microseconds: 946684800_000_000
const PG_EPOCH_OFFSET_US: i64 = 946_684_800_000_000;
let unix_us = pg_ts_us + PG_EPOCH_OFFSET_US;
```

**UUID**: 16 raw bytes. PG stores as `pg_sys::pg_uuid_t` (a `[u8; 16]`). Write as `DType::Binary` with an extension tag, or expand the Vortex Extension dtype system.

**JSONB**: Must be deserialized from PostgreSQL's internal binary jsonb format to text using `pg_sys::JsonbToCString` before storing as Utf8.

---

## 4. Vortex Write Path

### Session and Write Options

<!-- reviewed: Session type renamed to VortexSession; lives in vortex-session crate; re-exported as vortex::session::VortexSession -->
The Vortex write API is async-first. The top-level entry point is a `VortexSession` object which holds registered encodings:

```rust
use vortex::session::VortexSession;
use vortex_file::{VortexWriteOptions, WriteOptionsSessionExt};

// The default session registers all built-in encodings.
let session = VortexSession::default();

// Configure write options (compression, layout strategy).
// Using defaults is fine for the first implementation.
let write_options: VortexWriteOptions = session.write_options();
```

### Writing a File (Async API)

```rust
use tokio::fs::File as TokioFile;
use vortex::ArrayRef;

// <!-- reviewed: write() returns VortexResult<WriteSummary>, not VortexResult<()> -->
async fn write_vortex_file(
    session: &VortexSession,
    path: &std::path::Path,
    array_stream: impl vortex::array::ArrayStream + Send + 'static,
) -> vortex::error::VortexResult<()> {
    let mut file = TokioFile::create(path).await?;
    session
        .write_options()
        .write(&mut file, array_stream)
        .await?;  // returns WriteSummary; discard or use for row-count reporting
    Ok(())
}
```

For object store (S3) targets, replace `TokioFile` with any type implementing `vortex_io::VortexWrite` — the object_store crate provides async byte sinks that can be adapted.

### Building Arrays from Column Buffers

Use the `builders` module to accumulate values column by column:

```rust
use vortex_array::builders::{builder_with_capacity, ArrayBuilder};
use vortex_dtype::{DType, Nullability, PType};

// One builder per column; reset between chunks.
let mut int_builder = builder_with_capacity(
    &DType::Primitive(PType::I32, Nullability::Nullable),
    CHUNK_ROW_TARGET,
);

// Append each row's value (or null):
for (datum, isnull) in row_iter {
    if isnull {
        int_builder.append_null()?;
    } else {
        int_builder.append_scalar(&vortex::scalar::Scalar::from(datum_as_i32))?;
    }
}

let column_array: ArrayRef = int_builder.finish();
```

### Building a Struct Array (the root array for a table)

```rust
use vortex_array::arrays::StructArray;
use vortex_dtype::{DType, FieldName, FieldNames, Nullability};

// Collect one ArrayRef per column.
let field_names: FieldNames = vec![
    FieldName::from("id"),
    FieldName::from("name"),
].into();

let column_arrays: Vec<ArrayRef> = vec![id_array, name_array];

let struct_array = StructArray::try_new(
    field_names,
    column_arrays,
    row_count,
    // Validity for the struct itself (whether entire rows are null):
    vortex_array::validity::Validity::NonNullable,
)?;
```

### Constructing a Vortex Schema

The schema is implicit in the root array's DType. For `COPY TO`, build the schema once from the query's `TupleDesc`:

```rust
fn pg_tupdesc_to_vortex_dtype(tupdesc: *mut pg_sys::TupleDescData) -> DType {
    let natts = unsafe { (*tupdesc).natts } as usize;
    let mut names = Vec::with_capacity(natts);
    let mut dtypes = Vec::with_capacity(natts);

    for i in 0..natts {
        let attr = unsafe { pg_sys::TupleDescAttr(tupdesc, i as i32) };
        let name = unsafe {
            std::ffi::CStr::from_ptr((*attr).attname.data.as_ptr())
                .to_str()
                .unwrap_or("?")
                .to_owned()
        };
        let typoid = unsafe { (*attr).atttypid };
        let notnull = unsafe { (*attr).attnotnull };
        let nullability = if notnull {
            Nullability::NonNullable
        } else {
            Nullability::Nullable
        };
        names.push(FieldName::from(name));
        dtypes.push(pg_oid_to_vortex_dtype(typoid, nullability));
    }

    DType::Struct(
        StructDType::new(names.into(), dtypes),
        Nullability::NonNullable,
    )
}
```

### Chunking Strategy

| Parameter | Recommended Value | Rationale |
|---|---|---|
| `CHUNK_ROW_TARGET` | 122,880 | Matches Parquet default; fits L3 cache for many schemas |
| `CHUNK_BYTE_TARGET` | 128 MiB | Prevents runaway memory on wide tables |
| Min chunk on finalize | 1 row | Always flush the last partial chunk |

The `ChunkedArray::rechunk()` method can rebalance chunks after construction if needed:
```rust
chunked.rechunk(128 * 1024 * 1024, 122_880)?;
```

### Blocking Wrapper for Synchronous PostgreSQL Context

<!-- reviewed: pg_parquet uses LazyLock<Runtime> (simpler, std::sync::LazyLock stable since Rust 1.80), not OnceLock. -->
PostgreSQL extension hooks are synchronous. Vortex's write API is async. Bridge using a dedicated Tokio runtime:

```rust
use std::sync::LazyLock;
use tokio::runtime::Runtime;

// LazyLock is preferred over OnceLock — it's simpler and matches pg_parquet's pattern.
// Created lazily on first use (after fork), so safe in PostgreSQL's forking model.
pub(crate) static PG_BACKEND_TOKIO_RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| panic!("failed to create tokio runtime: {e}"))
});

// Call async code from sync context:
fn write_chunk_sync(/* ... */) {
    PG_BACKEND_TOKIO_RUNTIME.block_on(async {
        // ... async vortex write calls
    });
}
```

**Critical**: Use `current_thread` runtime, not `multi_thread`, because `block_on` cannot be called from within a running multi-threaded runtime. A separate background thread with `Runtime::spawn` + channel is an alternative if multiple async tasks are needed concurrently.

---

## 5. Vortex Read Path

### Opening a File

<!-- reviewed: Session renamed to VortexSession; OpenOptionsSessionExt trait must be imported -->
```rust
use vortex::session::VortexSession;
use vortex_file::OpenOptionsSessionExt;

let session = VortexSession::default();

// open_path resolves the file footer (async).
let vortex_file = tokio_runtime().block_on(async {
    session
        .open_options()
        .open_path(path)
        .await
})?;
```

For object store paths the open_options builder accepts a custom `SegmentSource` that reads from S3/GCS/Azure.

### Schema Validation

After opening, read the DType and validate it against the target table:

```rust
let file_dtype: &DType = vortex_file.dtype();
// file_dtype should be DType::Struct(...)
let DType::Struct(struct_dtype, _) = file_dtype else {
    return Err(/* not a struct-rooted file */);
};

// Compare field names and types against target tupdesc:
let target_dtype = pg_tupdesc_to_vortex_dtype(target_tupdesc);
// Check compatibility (allow coercions for compatible types).
```

Key metadata accessors:
```rust
let row_count: u64 = vortex_file.row_count();
let file_stats = vortex_file.file_stats(); // Option<&Arc<[StatsSet]>>
```

### Iterating Chunks

<!-- reviewed: into_stream() is internal; public API is into_array_stream(). with_projection takes Expression not Vec<usize>. -->
```rust
use vortex_scan::ScanBuilder;

let scan = vortex_file.scan()?;

// Optional: projection pushdown — only read needed columns.
// Use the Expression API: scan = scan.with_projection(select(["col1", "col2"], root()));
// import: use vortex::array::expr::{select, root};

// Collect chunks as an async stream:
// into_array_stream() is the public method; into_stream() is lower-level.
let stream = scan.into_array_stream()?; // returns VortexResult<impl ArrayStream + Send>

tokio_runtime().block_on(async {
    use futures::StreamExt;
    while let Some(chunk) = stream.next().await {
        let chunk: ArrayRef = chunk?;
        process_chunk(&chunk)?;
    }
    VortexResult::Ok(())
})?;
```

### Converting a Chunk Back to Individual Scalars (COPY FROM)

<!-- reviewed: scalar_at is a method on the Array trait (array.scalar_at(idx)?), NOT vortex_array::compute::scalar_at free function.
               StructArray::field(idx) does NOT exist; use struct_array.fields()[col_idx].clone() for index-based access. -->
Each chunk is a `StructArray`. Iterate rows:

```rust
use vortex_array::arrays::StructArray;
use vortex_array::Array; // brings scalar_at() into scope as a trait method

let struct_array = StructArray::try_from(chunk)?;
let nrows = struct_array.len();

for row in 0..nrows {
    // For each column, extract a Scalar then convert to Datum.
    for col_idx in 0..ncols {
        // CORRECT: index fields via .fields() slice, not .field(idx)
        let field_array: &ArrayRef = &struct_array.fields()[col_idx];
        // CORRECT: scalar_at is a method on the Array trait, not a free fn in compute
        let scalar = field_array.scalar_at(row)?;
        let datum: (pg_sys::Datum, bool) = vortex_scalar_to_datum(&scalar, typoid);
        values[col_idx] = datum.0;
        isnull[col_idx] = datum.1;
    }
    // Insert the row into PostgreSQL.
    let heap_tuple = unsafe {
        pg_sys::heap_form_tuple(tupdesc, values.as_mut_ptr(), isnull.as_mut_ptr())
    };
    unsafe { pg_sys::table_tuple_insert(rel, slot, estate, ...) };
}
```

<!-- reviewed: scalar_at is a method on the Array trait, NOT in vortex_array::compute. It works on any encoding. -->
`scalar_at` is a method on the `Array` trait (`array.scalar_at(index)?`) and works on any encoding without decompressing the entire array. For bulk reads, `into_canonical()` to get an uncompressed `Canonical` form is faster than calling `scalar_at` per element.

### Projection Pushdown

<!-- reviewed: with_projection() takes Expression, not Vec<usize>. Use select()/root() from vortex::array::expr. -->
Read only the columns actually present in the target table's column list (for `COPY table(col1, col2) FROM ...`):

```rust
// with_projection takes an Expression (not Vec<usize>).
// Use the select() expression builder:
use vortex::array::expr::{select, root};

let col_names: Vec<&str> = needed_columns.iter().map(|s| s.as_str()).collect();
let scan = vortex_file.scan()?.with_projection(select(col_names, root()));
```

Vortex's layout system ensures only projected column segments are fetched from the object store.

---

## 6. S3 / Object Store Integration

### URL Parsing

A path like `s3://my-bucket/path/to/data.vortex` must be parsed to determine the storage backend. pg_parquet uses the `url` crate for this:

```rust
use url::Url;

fn parse_storage_url(raw: &str) -> (StorageBackend, Url) {
    let url = Url::parse(raw).expect("invalid URL");
    match url.scheme() {
        "s3" | "s3a"  => (StorageBackend::S3, url),
        "az" | "abfs" => (StorageBackend::Azure, url),
        "gs"          => (StorageBackend::Gcs, url),
        "https"       => (StorageBackend::Http, url),
        "file" | ""   => (StorageBackend::Local, url),
        other => panic!("unsupported scheme: {}", other),
    }
}
```

### object_store Crate

pg_parquet uses **object_store 0.12.2** with features `aws`, `azure`, `gcp`, `http`, `fs`. pg_vortex should use the same version to avoid dependency conflicts. The object_store crate provides a uniform `ObjectStore` trait with async `put`, `get`, `list` methods.

**Building an S3 store**:

```rust
use object_store::aws::AmazonS3Builder;

let store = AmazonS3Builder::from_env()       // reads AWS_ACCESS_KEY_ID, etc.
    .with_bucket_name(bucket)
    .with_region(region)                       // falls back to us-east-1
    .with_imdsv2()                             // enables EC2 instance metadata
    .build()?;
```

**Authentication precedence** (automatic via `from_env()`):
1. `AWS_ACCESS_KEY_ID` + `AWS_SECRET_ACCESS_KEY` + optional `AWS_SESSION_TOKEN`
2. `~/.aws/credentials` file (`[default]` profile or `AWS_PROFILE`)
3. EC2 instance metadata (IMDSv2) — IAM role attached to instance
4. ECS task metadata endpoint

For GCS: `GoogleCloudStorageBuilder::from_env()` reads `GOOGLE_APPLICATION_CREDENTIALS`.

For Azure: `MicrosoftAzureBuilder::from_env()` reads `AZURE_STORAGE_ACCOUNT` + `AZURE_STORAGE_ACCESS_KEY` or managed identity.

### Bridging object_store Async I/O with PostgreSQL Synchronous Hooks

<!-- reviewed: pg_parquet uses LazyLock<Runtime>, not OnceLock. Updated to match. -->
PostgreSQL's COPY hooks are called from synchronous C code. The object_store API is fully async. Strategy (identical to pg_parquet):

```rust
// Use LazyLock (stable since Rust 1.80, simpler than OnceLock).
// LazyLock initialises on first access (after fork), avoiding the fork-safety issue.
use std::sync::LazyLock;
pub(crate) static PG_BACKEND_TOKIO_RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| panic!("failed to create tokio runtime: {e}"))
});

fn rt() -> &'static Runtime {
    &PG_BACKEND_TOKIO_RUNTIME
}
```

Then wrap every async call with `rt().block_on(...)`:

```rust
// Upload a completed Vortex file buffer to S3:
rt().block_on(async {
    let location = object_store::path::Path::from(object_path);
    store.put(&location, bytes_buffer.into()).await
})?;
```

**Pitfall**: Never call `rt().block_on(...)` from within an already-running async context. Since PostgreSQL backend threads are never themselves async, this is safe as long as the runtime is `current_thread` and you do not accidentally nest block_on calls.

### Streaming Write to Object Store

For large Vortex files avoid buffering the entire file in memory. Use `object_store::WriteMultipart` (for S3 multipart upload) or write to a local temp file first then upload:

```rust
// Option A: temp file + single upload (simpler, needs disk space)
let tmp = tempfile::NamedTempFile::new()?;
// ... write Vortex file to tmp ...
let bytes = tokio::fs::read(tmp.path()).await?;
store.put(&location, bytes.into()).await?;

// Option B: multipart upload (zero disk overhead)
let (multipart_id, mut writer) = store.put_multipart(&location).await?;
// feed chunks to writer as they are produced
```

---

## 7. Project Structure Recommendation

```
pg_vortex/
├── Cargo.toml                  # Workspace manifest; pgrx, vortex-*, object_store deps
├── pg_vortex.control           # Extension control file (comment, default_version, module_pathname)
├── sql/
│   └── pg_vortex--0.1.0.sql   # SQL installation script (GUC definitions, helper functions)
├── src/
│   ├── lib.rs                  # _PG_init, _PG_fini, hook registration, GUC setup, #[pg_module_magic]
│   ├── copy_handler.rs         # ProcessUtility_hook impl; routes COPY TO/FROM to submodules
│   ├── copy_to.rs              # COPY TO logic: SPI query execution, row buffering, flush to Vortex
│   ├── copy_from.rs            # COPY FROM logic: open Vortex file, iterate chunks, insert rows
│   ├── type_map.rs             # pg OID → Vortex DType conversion table; Datum ↔ Scalar converters
│   ├── schema.rs               # PgTupleDesc → Vortex StructDType; schema validation for COPY FROM
│   ├── object_store.rs         # URL parsing, AmazonS3Builder/Azure/GCS factory, Tokio runtime
│   ├── writer.rs               # Thin wrapper around vortex_file::VortexWriteOptions; chunk mgmt
│   ├── reader.rs               # Thin wrapper around vortex_file::VortexOpenOptions; chunk iteration
│   └── error.rs                # Unified error type bridging VortexError → pgrx ereport!()
└── tests/
    ├── integration/
    │   ├── copy_to_test.sql    # SQL-level tests: COPY TO local file, verify schema
    │   └── copy_from_test.sql  # SQL-level tests: COPY FROM, verify row count and values
    └── unit/
        └── type_map_tests.rs   # Rust unit tests for OID → DType mapping correctness
```

### File Responsibility Summary

| File | Responsibility |
|---|---|
| `lib.rs` | Registers `pg_module_magic!()`, installs `ProcessUtility_hook` in `_PG_init`, defines GUCs |
| `copy_handler.rs` | Inspects `CopyStmt` for `format 'vortex'`; dispatches to `copy_to` or `copy_from` |
| `copy_to.rs` | Drives SPI or table scan, buffers Datums into column Vecs, flushes Vortex chunks |
| `copy_from.rs` | Opens Vortex file, reads chunks, converts Scalars to Datums, inserts via heap API |
| `type_map.rs` | Bidirectional OID ↔ DType table; `datum_to_scalar()` and `scalar_to_datum()` converters |
| `schema.rs` | Converts `PgTupleDesc` to Vortex `StructDType`; validates file schema against table schema |
| `object_store.rs` | Parses storage URLs; builds `Arc<dyn ObjectStore>`; owns the `LazyLock<Runtime>` |
| `writer.rs` | Wraps `VortexWriteOptions`; manages chunk accumulation, flush, finalize |
| `reader.rs` | Wraps `VortexOpenOptions`; provides sync iterator over async chunk stream |
| `error.rs` | `VortexError` → `pgrx::ereport!()` bridge; maps `VortexResult<T>` to `pg_return_null!()` |

---

## 8. Dependency Recommendations

### Cargo.toml (complete dependencies section)

<!-- reviewed: multiple dependency fixes applied — see ARCHITECTURE_REVIEW.md Section 8 for full details -->
```toml
[package]
name = "pg_vortex"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib", "lib"]

[[bin]]
name = "pgrx_embed_pg_vortex"
path = "./src/bin/pgrx_embed.rs"

[features]
default = ["pg17"]
pg14 = ["pgrx/pg14", "pgrx-tests/pg14"]
pg15 = ["pgrx/pg15", "pgrx-tests/pg15"]
pg16 = ["pgrx/pg16", "pgrx-tests/pg16"]
pg17 = ["pgrx/pg17", "pgrx-tests/pg17"]
pg18 = ["pgrx/pg18", "pgrx-tests/pg18"]
pg_test = []

[dependencies]
# ── PostgreSQL extension framework ───────────────────────────────────────────
# Pin to an exact version. pgrx generates C header bindings at build time;
# any minor version change can break the ABI. 0.16.1 is the version used by
# pg_parquet (as of 2026-02) and is tested against PG 14-17.
pgrx = "=0.16.1"

# ── Vortex core ──────────────────────────────────────────────────────────────
# <!-- reviewed: vortex ecosystem latest is 0.59.4 (not 0.58). Updated to "0.59". -->
# The vortex crate re-exports vortex-array, vortex-dtype, vortex-io, vortex-file (feature-gated),
# vortex-scan, vortex-session. Prefer using vortex sub-paths for clarity.
vortex = "0.59"

# File I/O (Writer + Reader API). Provides VortexWriteOptions, VortexOpenOptions,
# VortexFile, Writer, BlockingWrite, WriteOptionsSessionExt, OpenOptionsSessionExt.
vortex-file = "0.59"

# Array builders for constructing arrays from scalar values.
vortex-array = "0.59"

# DType definitions (DType, PType, Nullability, StructDType, FieldNames, etc.)
vortex-dtype = "0.59"

# Scan builder for projection/filter pushdown during read. Provides ScanBuilder.
vortex-scan = "0.59"

# Session type (VortexSession). Required; not re-exported directly from vortex crate.
vortex-session = "0.59"

# <!-- reviewed: vortex-datetime-dtype was ABANDONED at 0.25.2 and does NOT exist at 0.59. -->
# <!-- reviewed: REPLACED with vortex-datetime-parts which is the current temporal encoding crate. -->
# Temporal array encoding (date, timestamp, time parts).
vortex-datetime-parts = "0.59"

# ── Object store ─────────────────────────────────────────────────────────────
# <!-- reviewed: =0.12.2 conflicts with vortex-file's ^0.12.4 requirement. FIXED to =0.12.5. -->
# =0.12.5 satisfies: (a) vortex-file's ^0.12.4 constraint, (b) pg_parquet's 0.12.x minor series.
# Do NOT use 0.13.x — it contains breaking API changes vs 0.12.x.
object_store = { version = "=0.12.5", default-features = false, features = ["aws", "azure", "gcp", "http", "fs"] }

# AWS credential loading from environment / ~/.aws / IMDSv2.
aws-config = { version = "1", default-features = false, features = ["rustls", "rt-tokio"] }

# ── Async runtime ────────────────────────────────────────────────────────────
# Required to drive async object_store and vortex-file APIs from sync PG hooks.
tokio = { version = "1", default-features = false, features = ["rt", "io-util", "time", "macros"] }
futures = "0.3"

# ── Utilities ────────────────────────────────────────────────────────────────
url = "2"
tempfile = "3"    # For temp-file-then-upload strategy for S3 writes

[dev-dependencies]
pgrx-tests = "=0.16.1"

# <!-- reviewed: pgrx-macros is NOT needed as a [build-dependencies] entry. -->
# <!-- reviewed: pg_parquet uses cfg_aliases for conditional compilation in build.rs. -->
[build-dependencies]
cfg_aliases = "0.2"

[profile.dev]
panic = "unwind"   # Required by pgrx

[profile.release]
panic = "unwind"   # Required by pgrx
opt-level = 3
lto = "fat"
codegen-units = 1
```

### Dependency Justifications

<!-- reviewed: dependency table updated to reflect verified versions and corrected crate names -->
| Crate | Version | Why |
|---|---|---|
| `pgrx` | `=0.16.1` | Exact pin required — pgrx generates C bindings at build time; even patch versions can change ABI. This is the version pg_parquet uses and is known-good against PG 14-17. Latest is 0.17.0 (adds pg18, requires edition=2024). |
| `vortex` (+ sub-crates) | `0.59` | Latest stable as of 2026-02. Vortex guarantees backward-compatible file reads from 0.36.0 onwards, but the Rust API is still pre-1.0. All vortex sub-crates release together from the same monorepo. |
| `vortex-file` | `0.59` | Provides `VortexWriteOptions`, `VortexOpenOptions`, `VortexFile`, `Writer`, `BlockingWrite`, `WriteOptionsSessionExt`, `OpenOptionsSessionExt`. |
| `vortex-scan` | `0.59` | Provides `ScanBuilder` for projection/filter pushdown, column iteration. `into_array_stream()` is the primary public stream method. |
| `vortex-session` | `0.59` | Provides `VortexSession` type (the new name for the former `Session`). Required by vortex-file's session extension traits. |
| `vortex-datetime-parts` | `0.59` | **REPLACES the defunct `vortex-datetime-dtype` crate** (abandoned at 0.25.2). Required for correct temporal array encoding (date, timestamp parts). |
| `object_store` | `=0.12.5` | Pin to 0.12.5 (NOT 0.12.2): satisfies vortex-file's `^0.12.4` requirement AND maintains pg_parquet 0.12.x minor-series alignment. 0.13.x has breaking API changes. Features: `aws`, `azure`, `gcp`, `http`, `fs`. |
| `aws-config` | `1` | Standard AWS SDK credential chain (env, file, IMDSv2). |
| `tokio` | `1` | async runtime; `current_thread` builder only — no multi-threaded spawning inside PG process. |

---

## 9. Key Risks and Gotchas

### 9.1 pgrx Version Compatibility

- **pgrx uses exact version pinning in its own ecosystem**. `cargo-pgrx` must match the `pgrx` crate version exactly. If you install `cargo-pgrx 0.16.1`, your `Cargo.toml` must specify `pgrx = "=0.16.1"`. A mismatch causes inscrutable link errors.
- **PostgreSQL version features**: pgrx uses cargo features (`pg14`, `pg15`, `pg16`, `pg17`) to select the correct PostgreSQL header bindings. Compile-time selection is required; you cannot build one binary for all PG versions.
- **pgrx 0.17+**: the pgrx project frequently renames internal types and changes `pg_sys` bindings between minor versions. Treat any upgrade as potentially breaking and audit all `pg_sys::*` call sites.
- **`#[pg_guard]` required on all `extern "C-unwind"` functions**: omitting it means Rust panics cross the FFI boundary as C++ exceptions, crashing the server process.
- **`shared_preload_libraries`**: Hook-installing extensions must be listed in `shared_preload_libraries` in `postgresql.conf`. Loading via `LOAD 'pg_vortex'` at runtime also works but only for the current session.

### 9.2 Memory Management Pitfalls

- **Datum pointers are not Rust references**: A `pg_sys::Datum` pointing into a `palloc`'d buffer is invalidated when the owning `MemoryContext` is reset. This happens after every SPI call that switches contexts. Always copy pass-by-reference datums (text, bytea, numeric, arrays, composites) into Rust-owned types before advancing to the next row.
  ```rust
  // WRONG — varlena pointer may be freed after SPI_execute
  let raw_ptr = datum as *mut pg_sys::varlena;

  // CORRECT — copy bytes into owned Vec
  let bytes = unsafe {
      let varlena = pg_sys::pg_detoast_datum(datum as *mut _);
      let len = pg_sys::VARSIZE_ANY_EXHDR(varlena) as usize;
      std::slice::from_raw_parts(pg_sys::VARDATA_ANY(varlena) as *const u8, len).to_vec()
  };
  ```
- **`MemoryContextReset` does not call Rust destructors**. Any Rust type holding PostgreSQL memory that implements `Drop` will NOT have `Drop::drop()` called when PG resets the context. Do not rely on `Drop` for cleanup of `pg_sys`-allocated resources; use explicit `pfree()` or context deletion calls.
- **Avoid allocating in per-tuple contexts for long-lived data**. Per-tuple memory contexts are reset after every row in executor nodes. Allocate long-lived data in `TopTransactionContext` or a custom child of `TopMemoryContext`.
- **Stack size**: PostgreSQL has a limited stack (typically 8 MB). Large Rust stack frames (big arrays/structs on the stack) can trigger `stack depth limit exceeded`. Prefer heap allocations (`Box`, `Vec`) for large data structures.

### 9.3 Vortex API Instability

- **Pre-1.0, pre-stability guarantee**: All vortex crates are below 1.0.0 as of early 2026. The Rust API can change in any release. The **file format** is stable from v0.36.0 (older files can be read by newer library versions), but the Rust API is not.
- **Rename risk**: The project was formerly at `spiraldb/vortex` and has migrated to `vortex-data/vortex`. Some crates on crates.io may still list the old GitHub URL. Check `Cargo.lock` for the correct source.
- **`vortex-file` async-first API**: The `Writer` and `VortexFile::scan()` are async. The `BlockingWriter` adapter exists but is not always complete. Monitor the `BlockingWriter` API for changes when upgrading.
- **`scalar_at` performance**: Calling `scalar_at` per-element on compressed arrays forces decompression of that element's encoding group. For reading many values, prefer `into_canonical()` to get an uncompressed `Canonical` array first, then read sequentially.
- **`StructArray::field()` panics on OOB**: There is no bounds-checked variant in early versions. Validate column indices against `struct_dtype.fields().len()` before calling.

### 9.4 PostgreSQL Version-Specific Issues

- **PG 14 vs PG 15+**: `table_tuple_insert` signature changed between PG 14 and 15 (addition of `BiState` parameter). pgrx handles this via conditional compilation, but call sites must use the pgrx-provided wrapper rather than raw `pg_sys::heap_insert`.
- **PG 16+ WAL changes**: In PG 16 the write-ahead log format changed for some bulk operations. Bulk insert via `COPY FROM` uses the heap AM's fast path; ensure `table_tuple_insert_speculative` is not used unintentionally.
- **`ProcessUtility_hook` signature**: The hook function signature includes `readOnlyTree: bool` which was added in PG 14. Extensions targeting PG 13 or earlier need conditional compilation.
- **Custom COPY format API (PG 18 future)**: There is a long-running commitfest patch (patch 4681 by Kouhei Sutou, ~v42 as of late 2025) to make COPY format extensible via `CopyFromRoutine` / `CopyToRoutine` structs in `copyapi.h`. This would be the clean long-term mechanism. When it lands in PG 18, pg_vortex should migrate away from `ProcessUtility_hook` to this API for correctness and composability.

### 9.5 Tokio Runtime in PostgreSQL Process

<!-- reviewed: OnceLock replaced by LazyLock throughout; LazyLock is lazy by design and handles fork safety correctly -->
- PostgreSQL uses `fork()` to create worker processes. A Tokio runtime spawned before `fork()` becomes unusable in the child (threads are not forked on Linux). Always create the Tokio runtime lazily using `LazyLock` (preferred, matches pg_parquet) so it is created after forking, not in `_PG_init`.
- Do not use `tokio::task::spawn_blocking` — PostgreSQL signal handlers (SIGTERM, SIGINT) expect the main thread to be interruptible at signal-safe points. Blocking the main thread in `block_on` is acceptable; parking background threads is not.

---

## 10. First Week Implementation Plan

The goal for week 1 is: `cargo pgrx build` succeeds, and `COPY (SELECT 42::int4, 'hello'::text) TO '/tmp/test.vortex' WITH (format 'vortex')` produces a valid Vortex file.

### Day 1: Scaffold and Build

1. **Initialize the project**:
   ```bash
   cargo install cargo-pgrx --version 0.16.1 --locked
   cargo pgrx init --pg17 $(which pg_config)
   cargo new --lib pg_vortex
   cd pg_vortex
   ```

2. **Write `Cargo.toml`**: Use the dependencies from Section 8. Start with only:
   ```toml
   pgrx = "=0.16.1"
   vortex = "0.58"
   vortex-file = "0.58"
   vortex-array = "0.58"
   vortex-dtype = "0.58"
   tokio = { version = "1", features = ["rt", "io-util"], default-features = false }
   ```
   Add object_store dependencies in Day 4.

3. **Write `pg_vortex.control`**:
   ```
   comment = 'Copy to/from Vortex columnar files'
   default_version = '0.1.0'
   module_pathname = '$libdir/pg_vortex'
   relocatable = false
   superuser = true
   ```

4. **Write minimal `src/lib.rs`**:
   <!-- reviewed: _PG_init: use extern "C-unwind" not "C"; remove unsafe from declaration -->
   ```rust
   use pgrx::prelude::*;
   pgrx::pg_module_magic!();

   #[pg_guard]
   #[no_mangle]
   pub extern "C-unwind" fn _PG_init() {
       // Hook registration goes here in Day 2.
   }
   ```

5. **Verify it compiles**:
   ```bash
   cargo pgrx build --pg-config $(which pg_config)
   ```
   If this fails, the most common cause is a `pgrx` version mismatch with `cargo-pgrx`. Verify both are exactly `0.16.1`.

### Day 2: Hook Registration

1. **Add `src/copy_handler.rs`**:
   ```rust
   use pgrx::prelude::*;

   static mut PREV_PROCESS_UTILITY: pg_sys::ProcessUtility_hook_type = None;

   pub unsafe fn install_hook() {
       PREV_PROCESS_UTILITY = pg_sys::ProcessUtility_hook;
       pg_sys::ProcessUtility_hook = Some(vortex_process_utility);
   }

   #[pg_guard]
   unsafe extern "C-unwind" fn vortex_process_utility(
       pstmt: *mut pg_sys::PlannedStmt,
       query_string: *const std::os::raw::c_char,
       read_only_tree: bool,
       context: pg_sys::ProcessUtilityContext,
       params: pg_sys::ParamListInfo,
       query_env: *mut pg_sys::QueryEnvironment,
       dest: *mut pg_sys::DestReceiver,
       qc: *mut pg_sys::QueryCompletion,
   ) {
       let node = (*pstmt).utilityStmt;
       if !node.is_null() && (*node).type_ == pg_sys::NodeTag::T_CopyStmt {
           let copy_stmt = node as *mut pg_sys::CopyStmt;
           if has_vortex_format(copy_stmt) {
               pgrx::warning!("pg_vortex: intercepted COPY with format=vortex");
               // TODO: actual implementation
               return;
           }
       }
       if let Some(prev) = PREV_PROCESS_UTILITY {
           prev(pstmt, query_string, read_only_tree, context, params, query_env, dest, qc);
       } else {
           pg_sys::standard_ProcessUtility(
               pstmt, query_string, read_only_tree, context,
               params, query_env, dest, qc,
           );
       }
   }

   unsafe fn has_vortex_format(copy_stmt: *mut pg_sys::CopyStmt) -> bool {
       // Walk the DefElem list looking for defname="format" defarg="vortex"
       let opts = (*copy_stmt).options;
       if opts.is_null() { return false; }
       // Use pgrx list iteration utilities
       false // placeholder
   }
   ```

2. **Wire into `_PG_init` in `lib.rs`**:
   <!-- reviewed: _PG_init must be extern "C-unwind" (not "C"), must NOT be unsafe, should check shared_preload_libraries -->
   ```rust
   #[pg_guard]
   #[no_mangle]
   pub extern "C-unwind" fn _PG_init() {
       if !unsafe { pgrx::pg_sys::process_shared_preload_libraries_in_progress } {
           panic!("pg_vortex must be loaded via shared_preload_libraries.");
       }
       unsafe { copy_handler::install_hook(); }
   }
   ```

3. **Test**: Restart PostgreSQL with the library in `shared_preload_libraries`, run:
   ```sql
   COPY (SELECT 1) TO '/dev/null' WITH (format 'vortex');
   -- Should print WARNING "intercepted COPY with format=vortex"
   ```

### Day 3: Type Mapping Skeleton

1. **Implement `src/type_map.rs`** for INT4 and TEXT only:
   ```rust
   use pgrx::pg_sys;
   use vortex_dtype::{DType, Nullability, PType};

   pub fn pg_oid_to_vortex_dtype(oid: pg_sys::Oid, nullable: bool) -> DType {
       let n = if nullable { Nullability::Nullable } else { Nullability::NonNullable };
       match oid {
           pg_sys::INT4OID  => DType::Primitive(PType::I32, n),
           pg_sys::TEXTOID | pg_sys::VARCHAROID => DType::Utf8(n),
           _ => DType::Utf8(Nullability::Nullable), // fallback
       }
   }
   ```

2. **Implement `src/schema.rs`**: `pg_tupdesc_to_vortex_dtype()` using the code from Section 4.

### Day 4: Minimal COPY TO (local file, INT4 + TEXT)

1. **Implement `src/writer.rs`**: Tokio runtime singleton (see Section 4), write function that takes a path and `ArrayRef`.

2. **Implement `src/copy_to.rs`**:
   - Connect SPI, execute the query.
   - Iterate `SPI_tuptable` rows.
   - For each column, extract datum → Rust native value.
   - After all rows, build `StructArray`, write to `/tmp/...vortex`.

3. **Wire `handle_vortex_copy` in `copy_handler.rs`** to call `copy_to::handle_copy_to()`.

4. **End-to-end test**:
   ```sql
   COPY (SELECT 42::int4, 'hello'::text AS name) TO '/tmp/test.vortex'
   WITH (format 'vortex');

   -- Verify file exists and is non-empty
   SELECT pg_stat_file('/tmp/test.vortex');
   ```

5. **Verify the file is readable** (optional Rust test):
   <!-- reviewed: Session::default() -> VortexSession::default(); OpenOptionsSessionExt must be imported -->
   ```rust
   use vortex::session::VortexSession;
   use vortex_file::OpenOptionsSessionExt;

   #[tokio::test]
   async fn test_read_back() {
       let session = VortexSession::default();
       let file = session.open_options().open_path("/tmp/test.vortex").await.unwrap();
       assert_eq!(file.row_count(), 1);
   }
   ```

### Day 5: Polish and CI

1. **Expand type mapping** to cover `bool`, `int2`, `int8`, `float4`, `float8`, `bytea`.
2. **Add GUC** `pg_vortex.enable_copy_hooks` (boolean, default on) — check in the hook before intercepting.
3. **Add integration tests** in `tests/integration/` using `cargo pgrx test`.
4. **Error handling**: replace all `unwrap()` / `panic!()` calls with proper `pgrx::ereport!()` or `VortexResult` propagation.
<!-- reviewed: cargo pgrx test syntax uses feature flag names, not --pg-version -->
5. **CI matrix**: GitHub Actions with `cargo pgrx test pg14`, `cargo pgrx test pg15`, `cargo pgrx test pg16`, `cargo pgrx test pg17`. (Note: the flag is the feature name `pg14` etc., not `--pg-version 14`.)

### Gotchas for Week 1

- If `cargo pgrx build` fails with linker errors about undefined symbols, ensure `pgrx` version in `Cargo.toml` exactly matches `cargo-pgrx` version.
- If you get `ERROR: extension "pg_vortex" must be loaded via shared_preload_libraries` — that message is from another extension; pg_vortex itself needs to be in `shared_preload_libraries` for `_PG_init` to run on startup. For testing, `LOAD 'pg_vortex'` works per-session.
- If `SPI_execute` returns `SPI_ERROR_*`, the query string is likely missing; always pass the full query text, not a `PlannedStmt`.
- Vortex `builder_with_capacity` requires the dtype to match the appended scalar type exactly. A type mismatch returns `VortexError::InvalidArgument` — handle it with `ereport!(ERROR, ...)`.

---

## References

- [pg_parquet GitHub (CrunchyData)](https://github.com/CrunchyData/pg_parquet)
- [pg_parquet Crunchy Blog Post](https://www.crunchydata.com/blog/pg_parquet-an-extension-to-connect-postgres-and-parquet)
- [vortex-data/vortex GitHub](https://github.com/vortex-data/vortex)
- [Vortex Documentation](https://docs.vortex.dev/)
- [vortex-file crate docs](https://docs.rs/vortex-file)
- [vortex-array crate docs](https://docs.rs/vortex-array)
- [pgrx crate docs](https://docs.rs/pgrx)
- [pgrx-pg-sys ProcessUtility_hook_type](https://docs.rs/pgrx-pg-sys/latest/pgrx_pg_sys/type.ProcessUtility_hook_type.html)
- [object_store crate docs](https://docs.rs/object_store)
- [Tokio bridging async with sync](https://tokio.rs/tokio/topics/bridging)
- [PostgreSQL COPY API (copy.c doxygen)](https://doxygen.postgresql.org/backend_2commands_2copy_8c_source.html)
- [Mastering Memory Contexts in pgrx](https://www.techbuddies.io/2026/01/31/mastering-memory-contexts-in-rust-pgrx-postgresql-extensions/)
- [Vortex DType Concepts](https://docs.vortex.dev/concepts/dtypes)
- [Vortex Rust Quickstart](https://docs.vortex.dev/quickstart/rust)
- [Make COPY format extendable (PG commitfest patch 4681)](https://commitfest.postgresql.org/patch/4681/)
