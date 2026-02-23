# ARCHITECTURE.md Review — Principal Engineer

**Reviewer**: Principal Engineer (automated review via live source verification)
**Date**: 2026-02-19
**Sources verified**: pgrx GitHub releases, crates.io sparse index, vortex-data/vortex GitHub source, CrunchyData/pg_parquet main branch (Cargo.toml + src/parquet_copy_hook/hook.rs + src/lib.rs)

---

## Summary

**VERDICT: APPROVED WITH CHANGES**

The architecture document is broadly correct and demonstrates a solid understanding of the problem space. However, there are **5 critical issues** that will cause build failures or runtime bugs if not fixed before implementation begins, and **8 recommended updates** that should be addressed to prevent wasted debugging time.

The most serious issues are: (1) a hard dependency version conflict between the pinned `object_store = "=0.12.2"` and `vortex-file`'s requirement of `object_store ^0.12.4`, (2) the `vortex-datetime-dtype` crate does not exist at version `0.58` — it was abandoned at `0.25.2`, (3) `scalar_at` is a method on the `Array` trait, not a free function in `vortex_array::compute`, (4) `StructArray::field()` does not exist — the correct method is `field_by_name()` or iteration via `fields()`, and (5) the `_PG_init` signature in the architecture is marked `unsafe` which differs from pg_parquet's actual pattern.

The vortex version ecosystem has stabilised at `0.59.4` (not `0.58`), the `Session` type is now `VortexSession` in `vortex-session`, and the scan API uses `into_array_stream()` not `into_stream()` as the primary method.

---

## Critical Issues (must fix before implementation)

### CRITICAL-1: `object_store` version conflict will break the build

**ARCHITECTURE.md pins**: `object_store = "=0.12.2"`
**`vortex-file 0.59.4` requires**: `object_store ^0.12.4`

Cargo exact-version pin `=0.12.2` does NOT satisfy `^0.12.4`. This will produce a dependency resolution error at `cargo build`. The latest available versions of `object_store` are `0.12.5`, `0.13.0`, and `0.13.1`. The pg_parquet `Cargo.toml` (verified on 2026-02-19) also pins `=0.12.2`, but pg_parquet does not depend on vortex-file, so it has no conflict. pg_vortex must choose a compatible version.

**Fix**: Change to `object_store = { version = "=0.12.5", ... }` which satisfies both pg_parquet compatibility (same minor, latest patch) and vortex-file's `^0.12.4` requirement.

### CRITICAL-2: `vortex-datetime-dtype` crate does not exist at version `0.58`

**ARCHITECTURE.md specifies**: `vortex-datetime-dtype = "0.58"`
**Reality**: The `vortex-datetime-dtype` crate was abandoned at version `0.25.2`. It is not published at any `0.5x` version. The crate was replaced by `vortex-datetime-parts` (which is at `0.59.4`) starting with the major vortex reorganisation around version `0.42`. The main `vortex` crate at `0.59.4` depends on `vortex-datetime-parts`, not `vortex-datetime-dtype`.

**Fix**: Replace `vortex-datetime-dtype = "0.58"` with `vortex-datetime-parts = "0.59"` in Cargo.toml. Review the changed module paths for temporal extension DTypes in implementation code.

### CRITICAL-3: `scalar_at` is not a free function in `vortex_array::compute`

**ARCHITECTURE.md Section 5 says**:
```rust
use vortex_array::compute::scalar_at;
let scalar = scalar_at(&field_array, row)?;
```

**Reality**: `scalar_at` is a method on the `Array` trait (defined in `vortex-array/src/array/mod.rs`). There is no free function `scalar_at` in `vortex_array::compute`. The compute module contains arithmetic, comparison, filter, take, etc. — not scalar element access.

**Correct usage**:
```rust
// scalar_at is a method on the Array trait
let scalar = field_array.scalar_at(row)?;
```

Import path: no special import needed beyond `use vortex_array::Array;` (the trait is in scope when using `ArrayRef`).

### CRITICAL-4: `StructArray::field()` does not exist

**ARCHITECTURE.md Section 5 says**:
```rust
let field_array: ArrayRef = struct_array.field(col_idx)?;
```

**Reality**: `StructArray` has no `field()` method. The correct methods are:
- `field_by_name(name: &str) -> VortexResult<ArrayRef>` — field access by name
- `fields() -> &[ArrayRef]` — returns all fields as a slice (index directly)

For index-based access use: `struct_array.fields()[col_idx].clone()`

### CRITICAL-5: `_PG_init` function signature is wrong

**ARCHITECTURE.md Section 1 shows**:
```rust
pub unsafe extern "C" fn _PG_init() { ... }
```

**pg_parquet actual signature** (verified from `src/lib.rs`):
```rust
#[pg_guard]
pub extern "C-unwind" fn _PG_init() { ... }
```

Two differences:
1. `extern "C"` should be `extern "C-unwind"` — this is required by pgrx for panic safety.
2. The function should NOT be `unsafe` — pg_parquet's `_PG_init` is safe (the unsafe operations are inside the body, properly scoped). Making it `unsafe` at the declaration level is incorrect pgrx idiom.

Additionally, pg_parquet guards `_PG_init` with a check:
```rust
if !unsafe { pgrx::pg_sys::process_shared_preload_libraries_in_progress } {
    panic!("pg_vortex must be loaded via shared_preload_libraries...");
}
```
This should also be in pg_vortex's `_PG_init`.

---

## Recommended Updates

### REC-1: Vortex version is `0.59.4`, not `0.58`

The latest stable vortex ecosystem version (verified on crates.io sparse index 2026-02-19) is `0.59.4`. The ARCHITECTURE.md specifies `"0.58"`. Since the architecture's version note says "at time of writing the vortex ecosystem is at ~0.58," the actual latest is `0.59.4`. Update all vortex dependency versions from `"0.58"` to `"0.59"` (or `"0.59.4"` for reproducibility).

### REC-2: `Session::default()` is now `VortexSession::default()`

The `Session` type mentioned in Sections 4 and 5 is now `VortexSession` from the `vortex-session` crate. The main `vortex` crate re-exports as `vortex::session::VortexSession`. The `VortexSession::default()` pattern is confirmed working in the official vortex examples. Update all code references from `Session::default()` and `use vortex::Session` to `VortexSession::default()` and `use vortex::session::VortexSession` (or `use vortex_session::VortexSession`).

### REC-3: pgrx 0.17.0 is now the latest stable; pg_parquet still uses 0.16.1

The latest pgrx is `0.17.0` (released Feb 2025). pg_parquet (as of 2026-02-19) still uses `pgrx = "=0.16.1"`. pgrx 0.17.0 adds pg18 support and requires Rust edition 2024 (`edition = "2024"`, `resolver = "3"`). The ARCHITECTURE.md recommendation to pin `=0.16.1` and match pg_parquet is correct. However, agents should be aware that `0.17.0` exists and has a migration path if pg18 support is needed. No change needed in the Cargo.toml recommendation; the note in Section 9.1 should mention 0.17.0 as the new latest.

### REC-4: Scan stream method is `into_array_stream()`, not `into_stream()`

**ARCHITECTURE.md Section 5 shows**:
```rust
let mut stream = scan.into_stream();
```

**Reality**: The primary public method is `into_array_stream()` which returns `VortexResult<impl ArrayStream + Send + 'static>`. The `into_stream()` method also exists (it's the lower-level form), but the docs recommend `into_array_stream()`. Update the example:
```rust
let stream = scan.into_array_stream()?;
tokio_runtime().block_on(async {
    use futures::StreamExt;
    while let Some(chunk) = stream.next().await {
        let chunk: ArrayRef = chunk?;
        // ...
    }
    VortexResult::Ok(())
})?;
```

### REC-5: `with_projection` takes `Expression`, not `Vec<usize>`

**ARCHITECTURE.md Section 5 shows**:
```rust
let projection: Vec<usize> = needed_column_indices;
let scan = vortex_file.scan()?.with_projection(projection);
```

**Reality**: `ScanBuilder::with_projection` takes an `Expression` (from `vortex_array::expr`), not a `Vec<usize>`. The projection expression system uses the `select()` function builder. The vortex crate's own example shows:
```rust
use vortex::scan;
scan.with_projection(select(["value"], root()))
```
For column index-based projection, agents will need to use the expression API.

### REC-6: `VortexWriteOptions::write()` signature difference

**ARCHITECTURE.md Section 4 shows** `session.write_options().write(&mut file, array_stream)` — this signature is correct but the return type is `VortexResult<WriteSummary>`, not `VortexResult<()>`. The example's `async fn write_vortex_file` return type should be `VortexResult<WriteSummary>` or explicitly discard the value.

### REC-7: `OnceLock` vs `LazyLock` for Tokio runtime

**ARCHITECTURE.md** uses `OnceLock<Runtime>` for the Tokio runtime. **pg_parquet** uses `LazyLock<Runtime>` (stabilised in Rust 1.80). `LazyLock` is simpler — no need for a wrapper function. Both work correctly. The pg_parquet pattern is preferred:
```rust
pub(crate) static PG_BACKEND_TOKIO_RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| panic!("failed to create tokio runtime: {e}"))
});
```

### REC-8: `FieldNames` vs `FieldName` in StructArray construction

**ARCHITECTURE.md Section 4 uses**:
```rust
let field_names: FieldNames = vec![FieldName::from("id"), FieldName::from("name")].into();
```

**Reality**: The `StructArray::try_new` signature (confirmed from vortex source) uses `FieldNames::from(["id", "value"])` — a direct array literal conversion. Both approaches may work via `From` impls, but the canonical API uses `FieldNames::from([...])`. The import path is `use vortex_array::dtype::FieldNames;`.

---

## Section-by-Section Findings

### Section 1: COPY Hook Mechanism — MINOR ISSUES

- **ACCURATE** overall. The `ProcessUtility_hook` mechanism is correct.
- **ISSUE**: The `_PG_init` signature uses `unsafe extern "C"` but should be `extern "C-unwind"` without `unsafe` at the declaration level (see CRITICAL-5).
- **ISSUE**: The hook function in Section 1's code example uses `pub unsafe extern "C-unwind"` which correctly includes `C-unwind`, but the `_PG_init` example does not.
- **MINOR**: The `vortex_process_utility` function correctly uses `extern "C-unwind"` — this is right.
- pg_parquet's actual hook is `extern "C-unwind"` without `unsafe` at declaration — pg_guard handles the safety boundary.
- The chain pattern (PREV_PROCESS_UTILITY_HOOK) is correct and verified against pg_parquet source.
- The `GucSetting<bool>` pattern for enable_copy_hooks is verified correct against pg_parquet.
- **MISSING**: pg_parquet checks `process_shared_preload_libraries_in_progress` in `_PG_init` and panics with a helpful error if the extension is not in `shared_preload_libraries`. Section 1 does not mention this guard but it should be in the implementation.

### Section 2: Row Iteration Protocol — ACCURATE

- `SPI_getbinval` signature is correct.
- `table_beginscan`, `table_scan_getnextslot`, `table_endscan`, `table_close` are all real `pg_sys` functions.
- `slot_getattr` is a real PostgreSQL function accessible via `pg_sys`.
- `heap_form_tuple` and `table_tuple_insert` are correct.
- The `PgMemoryContexts::CurrentMemoryContext.switch_to(|_| { ... })` pattern for COPY FROM memory management is correct pgrx idiom.
- Flush chunk strategy (122,880 rows / 128 MiB) is reasonable.

### Section 3: Type System Mapping — ACCURATE

- The OID → DType mapping table is correct. The epoch offset constants (10957 days, 946_684_800_000_000 µs) are verified correct (pg_parquet uses the same values).
- `DType::Utf8(n)`, `DType::Bool(n)`, `DType::Primitive(PType::I32, n)` syntax is correct.
- **NOTE**: The `DType::Decimal(precision, scale, n)` type exists as `DecimalDType` in newer vortex versions; verify the exact constructor.
- pg_parquet type_map comparison: pg_parquet's actual file is `src/type_compat/pg_arrow_type_conversions.rs` (not `type_map.rs`). The OID mappings in ARCHITECTURE.md are consistent with pg_parquet's approach.
- `DType::Extension` for UUID/date: verify the exact extension name strings against vortex-datetime-parts documentation, as these may have changed from the datetime-dtype era.

### Section 4: Vortex Write Path — NEEDS UPDATE

- **CRITICAL**: `use vortex::Session` → should be `use vortex::session::VortexSession` (or `use vortex_session::VortexSession`).
- **CRITICAL**: `session.write_options()` — this method exists via `WriteOptionsSessionExt` trait. Import `use vortex_file::WriteOptionsSessionExt;` needed.
- **ACCURATE**: `VortexWriteOptions` exists and has `write(W, S)` async method.
- **ACCURATE**: `builder_with_capacity` and `ArrayBuilder` trait exist in `vortex_array::builders`.
- **MINOR**: `int_builder.append_scalar(&vortex::scalar::Scalar::from(...))` — verify `append_scalar` is the right method name (vs `push_value` or `append_value`).
- **ACCURATE**: `StructArray::try_new` exists.
- **ISSUE**: `StructArray::try_new` parameter for field names: use `FieldNames::from(["col"])` as shown in vortex official examples.
- **ACCURATE**: `Validity::NonNullable` enum variant used in StructArray construction.

### Section 5: Vortex Read Path — NEEDS UPDATE

- **CRITICAL**: `scalar_at` is a method on `Array` trait, not `vortex_array::compute::scalar_at` free function (see CRITICAL-3).
- **CRITICAL**: `struct_array.field(col_idx)` does not exist; use `struct_array.fields()[col_idx].clone()` for index-based access (see CRITICAL-4).
- **UPDATE NEEDED**: `scan.into_stream()` → `scan.into_array_stream()?` (see REC-4).
- **UPDATE NEEDED**: `scan.with_projection(projection)` takes `Expression` not `Vec<usize>` (see REC-5).
- **ACCURATE**: `session.open_options()` via `OpenOptionsSessionExt` trait exists.
- **ACCURATE**: `open_path()` method exists on `VortexOpenOptions`.
- **ACCURATE**: `vortex_file.row_count()`, `vortex_file.dtype()`, `vortex_file.file_stats()` all exist.
- **ACCURATE**: `vortex_file.scan()` returns `VortexResult<ScanBuilder<ArrayRef>>`.
- **ACCURATE**: `ScanBuilder` is from `vortex-scan` and is re-exported via vortex crate.

### Section 6: S3 / Object Store Integration — MINOR ISSUES

- **ISSUE**: The pinned version `=0.12.2` conflicts with vortex-file (see CRITICAL-1). Must change to `=0.12.5`.
- **ACCURATE**: `AmazonS3Builder::from_env()` pattern is correct.
- **ACCURATE**: `GoogleCloudStorageBuilder` and `MicrosoftAzureBuilder` patterns are correct.
- **ACCURATE**: Single-threaded Tokio runtime strategy is correct and matches pg_parquet.
- **UPDATE NEEDED**: Use `LazyLock<Runtime>` instead of `OnceLock<Runtime>` to match pg_parquet (see REC-7). Not blocking but cleaner.
- **MINOR**: `object_store::WriteMultipart` API may have changed in 0.12.x; verify before implementing multipart upload.

### Section 7: Project Structure Recommendation — ACCURATE

- The file layout is sensible and consistent with pg_parquet's structure.
- One note: pg_parquet uses `parquet_copy_hook/hook.rs` as a submodule of `parquet_copy_hook.rs` — the flat layout in ARCHITECTURE.md is simpler and appropriate for a first implementation.
- `extension_sql_file!` macro (used in pg_parquet) is not mentioned but should be considered for the SQL bootstrap file.

### Section 8: Dependency Recommendations — NEEDS UPDATE

Multiple issues (see Critical Issues and Recommended Updates):

| Issue | Detail |
|-------|---------|
| `object_store = "=0.12.2"` | Must be `=0.12.5` (CRITICAL-1) |
| `vortex-datetime-dtype = "0.58"` | Crate abandoned at 0.25.2; use `vortex-datetime-parts = "0.59"` (CRITICAL-2) |
| All vortex crates at `"0.58"` | Latest is `0.59.4`; update to `"0.59"` (REC-1) |
| `pgrx-macros = "=0.16.1"` in `[build-dependencies]` | pg_parquet does NOT have `pgrx-macros` as a build dependency; pg_parquet uses `cfg_aliases = "0.2"` instead. Remove `pgrx-macros` from build-dependencies unless specifically needed. |
| `edition = "2021"` | Fine for pgrx 0.16.1; if upgrading to 0.17.0 later, will need `edition = "2024"` |

### Section 9: Key Risks and Gotchas — ACCURATE

- All risk items are valid and correctly described.
- Section 9.3 mentions `vortex-file`'s `BlockingWriter` — confirmed to exist as `BlockingWrite` struct in vortex-file docs.
- Section 9.4's PG 18 comment is accurate: the `ProcessUtility_hook` signature is stable through PG 17; PG 18 COPY format API changes are real (commitfest patch 4681).
- Section 9.5 (`fork()` + Tokio) is correct: using `LazyLock` (pg_parquet's approach) already handles this since `LazyLock` initialises lazily on first access, which happens after fork.

### Section 10: First Week Implementation Plan — MINOR ISSUES

- **Day 1**: The `cargo pgrx init` step is correct but note: `cargo pgrx init` sets up a local PostgreSQL installation; if a system PostgreSQL is already present, use `cargo pgrx init --pg17 $(which pg_config)` only. The instructions are accurate.
- **Day 1**: `pgrx-macros = "=0.16.1"` in build-dependencies should be removed (see Section 8 note above).
- **Day 2**: The hook function signature in the Day 2 scaffold uses `unsafe extern "C-unwind"` which is correct. However the code omits `#[pg_guard]` on the `has_vortex_format` helper — not required since it's not an extern C function, just a Rust fn.
- **Day 4 verification test**: The `vortex::Session::default()` call in the Rust test should be `VortexSession::default()`.
- **Day 4**: The SPI-based approach for COPY TO works for queries. For `COPY table TO ...` (table-based, not query-based), the extension needs to use the table scan path from Section 2, not SPI.
- **Day 5**: `cargo pgrx test --pg-version 14` — correct syntax is `cargo pgrx test pg14` (the feature flag name, not `--pg-version`).

---

## Verified Dependency Versions

| Dependency | ARCH.md version | Latest on crates.io | pg_parquet uses | Recommendation |
|---|---|---|---|---|
| `pgrx` | `=0.16.1` | `0.17.0` | `=0.16.1` | Keep `=0.16.1` to match pg_parquet; note 0.17.0 adds pg18, needs edition=2024 |
| `vortex` (meta-crate) | `0.58` | `0.59.4` | N/A | Update to `"0.59"` |
| `vortex-file` | `0.58` | `0.59.4` | N/A | Update to `"0.59"` |
| `vortex-array` | `0.58` | `0.59.4` | N/A | Update to `"0.59"` |
| `vortex-dtype` | `0.58` | `0.59.4` | N/A | Update to `"0.59"` |
| `vortex-scan` | `0.58` | `0.59.4` | N/A | Update to `"0.59"` |
| `vortex-datetime-dtype` | `0.58` | **0.25.2 (DEAD)** | N/A | **REPLACE** with `vortex-datetime-parts = "0.59"` |
| `object_store` | `=0.12.2` | `0.13.1` | `=0.12.2` | **CHANGE to `=0.12.5`** — satisfies vortex-file's `^0.12.4` AND maintains pg_parquet minor-version alignment |
| `aws-config` | `1` | `1.x` | `1` | OK |
| `tokio` | `1` | `1.x` | `1` | OK |
| `futures` | `0.3` | `0.3.x` | `0.3` | OK |
| `url` | `2` | `2.x` | `2` | OK |
| `tempfile` | `3` | `3.x` | Not used | OK |
| `pgrx-macros` (build-dep) | `=0.16.1` | `0.17.0` | **Not used** | **REMOVE** — pg_parquet doesn't need this as build-dep |

---

## Conclusion

### What agents 3, 4, 5 must know before starting:

1. **The vortex `Session` type is `VortexSession`** from `vortex-session`. Replace every `Session::default()` with `VortexSession::default()` and every `use vortex::Session` with `use vortex::session::VortexSession`.

2. **`scalar_at` is `array.scalar_at(idx)?`**, a method on the `Array` trait. Not a free function in compute. The call pattern is `field_array.scalar_at(row)?`.

3. **`StructArray::field(idx)` does not exist.** For index-based access, use `struct_array.fields()[col_idx].clone()`. For name-based access, use `struct_array.field_by_name("col_name")?`.

4. **The `object_store` pin must be `=0.12.5`**, not `=0.12.2`. The `=0.12.2` pin will cause `cargo build` to fail because vortex-file requires `^0.12.4`.

5. **Remove `vortex-datetime-dtype` from Cargo.toml entirely.** Use `vortex-datetime-parts = "0.59"` for temporal extension types. The datetime-dtype crate topped out at 0.25.2.

6. **The scan stream API is `scan.into_array_stream()?`**, returning `VortexResult<impl ArrayStream>`. Drive it with `futures::StreamExt::next()`.

7. **Projection is via `Expression`**, not `Vec<usize>`. Study `vortex_array::expr::select()` and `root()` for building column-selection expressions.

8. **`_PG_init` should be `pub extern "C-unwind" fn _PG_init()`**, not `unsafe extern "C"`. Add the shared_preload_libraries guard at the start of `_PG_init`.

9. **Use `LazyLock<Runtime>`** (not `OnceLock`) for the Tokio runtime singleton, matching pg_parquet's pattern.

10. **All vortex crates should be pinned at `"0.59"`** (or `"0.59.4"` for reproducibility). The ecosystem is a tight monorepo and all crates release together.

11. **Remove `pgrx-macros` from `[build-dependencies]`.** It is not needed as a direct build dependency; pgrx internally handles its own macro infrastructure.
