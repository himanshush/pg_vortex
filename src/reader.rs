//! Vortex file reader — COPY FROM read path.
//!
//! This module opens a Vortex file, streams all chunks into memory, and exposes
//! a row-by-row interface that `copy_handler.rs` uses to insert rows into a
//! PostgreSQL table.

use std::sync::LazyLock;

use futures::StreamExt;
use pgrx::pg_sys;
use tokio::runtime::Runtime;
use vortex_array::Array;
use vortex_array::ArrayRef;
use vortex_array::Canonical;
use vortex_array::arrays::StructArray;
use vortex_array::stream::ArrayStreamExt;
use vortex_dtype::DType;
use vortex_file::{OpenOptionsSessionExt, register_default_encodings};
use vortex_io::session::RuntimeSessionExt;
use vortex_session::VortexSession;

use crate::error::PgVortexError;
use crate::type_map::tupdesc_to_struct_dtype;

// ---------------------------------------------------------------------------
// Tokio runtime — reuse from writer.rs if available, or re-declare here.
// We simply re-use the same LazyLock defined in writer.rs by importing it.
// ---------------------------------------------------------------------------

/// A single-threaded Tokio runtime for driving async Vortex I/O calls from
/// the synchronous PostgreSQL COPY hook.  Initialised lazily after fork.
pub(crate) static TOKIO_RT: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| panic!("pg_vortex: failed to create tokio runtime: {e}"))
});

// ---------------------------------------------------------------------------
// VortexReader
// ---------------------------------------------------------------------------

/// Buffered reader that loads all chunks from a Vortex file and exposes a
/// synchronous row-by-row API for use from PostgreSQL's COPY hook.
pub struct VortexReader {
    /// All chunks loaded from the Vortex file.
    chunks: Vec<ArrayRef>,
    /// Index into `chunks` of the current chunk being iterated.
    current_chunk_idx: usize,
    /// Row index within the current chunk.
    current_row: usize,
    /// Total number of rows in the current chunk (cached to avoid repeated `.len()` calls).
    current_chunk_len: usize,
    /// PostgreSQL type OIDs for each column (parallel to tupdesc columns).
    col_oids: Vec<pg_sys::Oid>,
    /// Total rows yielded so far.
    pub rows_read: u64,
    /// Number of non-dropped columns (used for bounds checking).
    ncols: usize,
}

impl VortexReader {
    /// Open a local Vortex file and load all chunks into memory.
    ///
    /// `tupdesc` is the target table's descriptor; it is used to:
    /// 1. Validate that the file schema is compatible with the table.
    /// 2. Cache column type OIDs for fast Scalar → Datum conversion in `read_next_row`.
    pub fn new(
        path: &str,
        tupdesc: &pgrx::PgTupleDesc,
    ) -> Result<Self, PgVortexError> {
        // Build col_oids from tupdesc (non-dropped columns only, in order).
        let mut col_oids: Vec<pg_sys::Oid> = Vec::new();
        for i in 0..tupdesc.len() {
            let attr = match tupdesc.get(i) {
                Some(a) => a,
                None => continue,
            };
            if attr.is_dropped() {
                continue;
            }
            col_oids.push(attr.atttypid);
        }
        let ncols = col_oids.len();

        // Open the vortex file and collect all chunks using the Tokio runtime.
        let path_owned = path.to_owned();
        let chunks = TOKIO_RT.block_on(async move {
            open_and_collect_chunks(&path_owned).await
        })?;

        // Validate schema: check that the file has a Struct root dtype.
        // We do a lightweight check: ncols in the file must match ncols in tupdesc.
        if let Some(first) = chunks.first() {
            match first.dtype() {
                DType::Struct(struct_fields, _) => {
                    let file_ncols = struct_fields.names().len();
                    if file_ncols != ncols {
                        return Err(PgVortexError::SchemaMismatch {
                            expected: format!("{} columns (from table descriptor)", ncols),
                            got: format!("{} columns (from vortex file)", file_ncols),
                        });
                    }
                }
                other => {
                    return Err(PgVortexError::SchemaMismatch {
                        expected: "DType::Struct root array".to_string(),
                        got: format!("{:?}", other),
                    });
                }
            }
        }

        // Compute the initial chunk length.
        let current_chunk_len = chunks.first().map(|c| c.len()).unwrap_or(0);

        Ok(Self {
            chunks,
            current_chunk_idx: 0,
            current_row: 0,
            current_chunk_len,
            col_oids,
            rows_read: 0,
            ncols,
        })
    }

    /// Return the next row as a vector of `(Datum, is_null)` pairs.
    ///
    /// Returns `Ok(None)` when all rows have been exhausted.
    ///
    /// # Safety
    /// Variable-length Datums (text, bytea) are `palloc`'d in the current
    /// PostgreSQL memory context.  The caller must ensure that the resulting
    /// Datums are consumed (inserted into a tuple) before any memory context
    /// reset occurs.
    pub fn read_next_row(
        &mut self,
    ) -> Result<Option<Vec<(pg_sys::Datum, bool)>>, PgVortexError> {
        // Advance chunks until we find one with remaining rows.
        loop {
            if self.current_chunk_idx >= self.chunks.len() {
                return Ok(None);
            }
            if self.current_row < self.current_chunk_len {
                break;
            }
            // Move to the next chunk.
            self.current_chunk_idx += 1;
            self.current_row = 0;
            if self.current_chunk_idx < self.chunks.len() {
                self.current_chunk_len = self.chunks[self.current_chunk_idx].len();
            } else {
                return Ok(None);
            }
        }

        let chunk = &self.chunks[self.current_chunk_idx];
        let row = self.current_row;

        // Convert to canonical form to get a StructArray.
        let canonical = chunk.to_canonical();
        let struct_array = match canonical {
            Canonical::Struct(sa) => sa,
            other => {
                return Err(PgVortexError::SchemaMismatch {
                    expected: "Canonical::Struct chunk".to_string(),
                    got: format!("{:?}", other),
                });
            }
        };

        let fields = struct_array.fields();

        if fields.len() != self.ncols {
            return Err(PgVortexError::SchemaMismatch {
                expected: format!("{} columns", self.ncols),
                got: format!("{} fields in chunk", fields.len()),
            });
        }

        let mut result: Vec<(pg_sys::Datum, bool)> = Vec::with_capacity(self.ncols);

        for col_idx in 0..self.ncols {
            let field = &fields[col_idx];
            // scalar_at panics on OOB — bounds-check first.
            if row >= field.len() {
                return Err(PgVortexError::VortexError(format!(
                    "row {} out of bounds for column {} (len {})",
                    row,
                    col_idx,
                    field.len()
                )));
            }
            let scalar = field.scalar_at(row);
            let typoid = self.col_oids[col_idx];
            let datum_pair = scalar_to_datum(&scalar, typoid)?;
            result.push(datum_pair);
        }

        self.current_row += 1;
        self.rows_read += 1;

        if self.rows_read > 0 && self.rows_read % 1_000_000 == 0 {
            pgrx::log!("pg_vortex: read {}M rows", self.rows_read / 1_000_000);
        }

        Ok(Some(result))
    }

    /// Return the total number of rows across all chunks.
    pub fn total_rows(&self) -> u64 {
        self.chunks.iter().map(|c| c.len() as u64).sum()
    }
}

// ---------------------------------------------------------------------------
// Async file open + chunk collection
// ---------------------------------------------------------------------------

async fn open_and_collect_chunks(path: &str) -> Result<Vec<ArrayRef>, PgVortexError> {
    let mut session = VortexSession::empty().with_tokio();
    register_default_encodings(&mut session);

    let vortex_file = session
        .open_options()
        .open(path)
        .await
        .map_err(|e| PgVortexError::VortexError(format!("open vortex file '{}': {e}", path)))?;

    // Collect all chunks from the scan stream.
    let stream = vortex_file
        .scan()
        .map_err(|e| PgVortexError::VortexError(format!("vortex scan init: {e}")))?
        .into_array_stream()
        .map_err(|e| PgVortexError::VortexError(format!("vortex into_array_stream: {e}")))?;

    let mut chunks: Vec<ArrayRef> = Vec::new();

    futures::pin_mut!(stream);
    while let Some(chunk_result) = stream.next().await {
        let chunk = chunk_result
            .map_err(|e| PgVortexError::VortexError(format!("reading vortex chunk: {e}")))?;
        chunks.push(chunk);
    }

    Ok(chunks)
}

// ---------------------------------------------------------------------------
// Scalar → Datum conversion
// ---------------------------------------------------------------------------

/// Convert a Vortex `Scalar` to a `(Datum, is_null)` pair suitable for
/// insertion into a PostgreSQL TupleTableSlot.
///
/// For variable-length types (text, bytea) the data is `palloc`'d into the
/// current PostgreSQL memory context.
///
/// # Safety
/// This function calls `pgrx::pg_sys::palloc` for variable-length types.
/// The caller must ensure it is called within a valid PostgreSQL memory context.
fn scalar_to_datum(
    scalar: &vortex_scalar::Scalar,
    typoid: pg_sys::Oid,
) -> Result<(pg_sys::Datum, bool), PgVortexError> {
    use vortex_dtype::{DType, PType};

    // Check nullability first.
    if scalar.is_null() {
        return Ok((pg_sys::Datum::from(0usize), true));
    }

    match typoid {
        // --- bool ---
        pg_sys::BOOLOID => {
            let val = scalar
                .as_bool()
                .value()
                .ok_or_else(|| PgVortexError::VortexError("bool scalar is null".into()))?;
            Ok((pg_sys::Datum::from(val as u8), false))
        }

        // --- smallint (i16) ---
        pg_sys::INT2OID => {
            let prim = scalar.as_primitive();
            let val: i16 = prim
                .typed_value::<i16>()
                .ok_or_else(|| PgVortexError::VortexError("i16 scalar is null".into()))?;
            Ok((pg_sys::Datum::from(val as i32), false))
        }

        // --- integer (i32) ---
        pg_sys::INT4OID => {
            let prim = scalar.as_primitive();
            let val: i32 = prim
                .typed_value::<i32>()
                .ok_or_else(|| PgVortexError::VortexError("i32 scalar is null".into()))?;
            Ok((pg_sys::Datum::from(val), false))
        }

        // --- bigint (i64) ---
        pg_sys::INT8OID => {
            let prim = scalar.as_primitive();
            let val: i64 = prim
                .typed_value::<i64>()
                .ok_or_else(|| PgVortexError::VortexError("i64 scalar is null".into()))?;
            Ok((pg_sys::Datum::from(val), false))
        }

        // --- float4 (f32) ---
        pg_sys::FLOAT4OID => {
            let prim = scalar.as_primitive();
            let val: f32 = prim
                .typed_value::<f32>()
                .ok_or_else(|| PgVortexError::VortexError("f32 scalar is null".into()))?;
            // float4 is pass-by-value in PostgreSQL: the 32-bit float bit pattern
            // is stored directly in the Datum (zero-extended to 64 bits).
            Ok((pg_sys::Datum::from(val.to_bits() as usize), false))
        }

        // --- float8 (f64) ---
        pg_sys::FLOAT8OID => {
            let prim = scalar.as_primitive();
            let val: f64 = prim
                .typed_value::<f64>()
                .ok_or_else(|| PgVortexError::VortexError("f64 scalar is null".into()))?;
            // On 64-bit platforms where FLOAT8PASSBYVAL=true (including aarch64),
            // float8 is pass-by-value: store the bit pattern directly in the Datum.
            Ok((pg_sys::Datum::from(val.to_bits() as usize), false))
        }

        // --- OID (u32) ---
        pg_sys::OIDOID => {
            let prim = scalar.as_primitive();
            let val: u32 = prim
                .typed_value::<u32>()
                .ok_or_else(|| PgVortexError::VortexError("u32 scalar is null".into()))?;
            Ok((pg_sys::Datum::from(val as usize), false))
        }

        // --- text / varchar / name / bpchar ---
        pg_sys::TEXTOID | pg_sys::VARCHAROID | pg_sys::NAMEOID | pg_sys::BPCHAROID => {
            let utf8 = scalar.as_utf8();
            let buf_str = utf8
                .value()
                .ok_or_else(|| PgVortexError::VortexError("utf8 scalar is null".into()))?;
            let bytes: &[u8] = buf_str.as_ref();
            let datum = unsafe { palloc_text(bytes) };
            Ok((datum, false))
        }

        // --- numeric (serialized as text) ---
        pg_sys::NUMERICOID => {
            let utf8 = scalar.as_utf8();
            let buf_str = utf8
                .value()
                .ok_or_else(|| PgVortexError::VortexError("numeric scalar is null".into()))?;
            let s: &str = buf_str.as_ref();
            let datum = unsafe { text_to_numeric_datum(s)? };
            Ok((datum, false))
        }

        // --- bytea (binary) ---
        pg_sys::BYTEAOID => {
            let bin = scalar.as_binary();
            let buf = bin
                .value()
                .ok_or_else(|| PgVortexError::VortexError("binary scalar is null".into()))?;
            let bytes: &[u8] = buf.as_ref();
            let datum = unsafe { palloc_bytea(bytes) };
            Ok((datum, false))
        }

        // --- uuid (stored as canonical UUID string, parsed back via uuid_in) ---
        pg_sys::UUIDOID => {
            let utf8 = scalar.as_utf8();
            let buf_str = utf8
                .value()
                .ok_or_else(|| PgVortexError::VortexError("uuid scalar is null".into()))?;
            let s: &str = buf_str.as_ref();
            let datum = unsafe { text_to_uuid_datum(s)? };
            Ok((datum, false))
        }

        // --- date (i32: days since PG epoch 2000-01-01) ---
        pg_sys::DATEOID => {
            let prim = scalar.as_primitive();
            let val: i32 = prim
                .typed_value::<i32>()
                .ok_or_else(|| PgVortexError::VortexError("date scalar is null".into()))?;
            Ok((pg_sys::Datum::from(val), false))
        }

        // --- timestamp / timestamptz / time (i64: microseconds) ---
        pg_sys::TIMESTAMPOID | pg_sys::TIMESTAMPTZOID | pg_sys::TIMEOID => {
            let prim = scalar.as_primitive();
            let val: i64 = prim
                .typed_value::<i64>()
                .ok_or_else(|| PgVortexError::VortexError("timestamp scalar is null".into()))?;
            Ok((pg_sys::Datum::from(val), false))
        }

        // --- interval (serialized as text) ---
        pg_sys::INTERVALOID => {
            let utf8 = scalar.as_utf8();
            let buf_str = utf8
                .value()
                .ok_or_else(|| PgVortexError::VortexError("interval scalar is null".into()))?;
            let s: &str = buf_str.as_ref();
            let datum = unsafe { text_to_interval_datum(s)? };
            Ok((datum, false))
        }

        // --- json / jsonb (stored as UTF-8 text) ---
        pg_sys::JSONOID => {
            let utf8 = scalar.as_utf8();
            let buf_str = utf8
                .value()
                .ok_or_else(|| PgVortexError::VortexError("json scalar is null".into()))?;
            let bytes: &[u8] = buf_str.as_ref();
            let datum = unsafe { palloc_text(bytes) };
            Ok((datum, false))
        }

        pg_sys::JSONBOID => {
            let utf8 = scalar.as_utf8();
            let buf_str = utf8
                .value()
                .ok_or_else(|| PgVortexError::VortexError("jsonb scalar is null".into()))?;
            let s: &str = buf_str.as_ref();
            // Convert text representation to jsonb Datum via DirectFunctionCall.
            let datum = unsafe { text_to_jsonb_datum(s)? };
            Ok((datum, false))
        }

        other => Err(PgVortexError::UnsupportedType(format!(
            "no scalar_to_datum impl for OID {}",
            other.to_u32()
        ))),
    }
}

// ---------------------------------------------------------------------------
// palloc helpers
// ---------------------------------------------------------------------------

/// Allocate a PostgreSQL `text` varlena in the current memory context.
///
/// # Safety
/// Must be called from within a valid PostgreSQL memory context.
unsafe fn palloc_text(bytes: &[u8]) -> pg_sys::Datum {
    // Use PostgreSQL's own cstring_to_text_with_len — it correctly allocates
    // and initialises the varlena header in the current memory context.
    let ptr = unsafe {
        pg_sys::cstring_to_text_with_len(bytes.as_ptr() as *const i8, bytes.len() as i32)
    };
    pg_sys::Datum::from(ptr as usize)
}

/// Allocate a PostgreSQL `bytea` varlena in the current memory context.
///
/// # Safety
/// Must be called from within a valid PostgreSQL memory context.
unsafe fn palloc_bytea(bytes: &[u8]) -> pg_sys::Datum {
    // bytea uses the same varlena layout as text.
    unsafe { palloc_text(bytes) }
}

/// Allocate a PostgreSQL `float8` datum (pass-by-reference).
///
/// # Safety
/// Must be called from within a valid PostgreSQL memory context.
unsafe fn palloc_f64(val: f64) -> pg_sys::Datum {
    let ptr = unsafe { pg_sys::palloc(std::mem::size_of::<f64>()) as *mut f64 };
    unsafe { std::ptr::write(ptr, val) };
    pg_sys::Datum::from(ptr as usize)
}

/// Parse a numeric string and return a PostgreSQL `numeric` Datum.
///
/// # Safety
/// Must be called from within a valid PostgreSQL memory context.
unsafe fn text_to_numeric_datum(s: &str) -> Result<pg_sys::Datum, PgVortexError> {
    let cstr = std::ffi::CString::new(s)
        .map_err(|_| PgVortexError::VortexError("NUL byte in numeric string".into()))?;
    // numeric_in(cstring, oid, typmod)
    let datum = unsafe {
        pgrx::direct_function_call_as_datum(
            pg_sys::numeric_in,
            &[
                Some(pg_sys::Datum::from(cstr.as_ptr() as usize)),
                Some(pg_sys::Datum::from(pg_sys::InvalidOid.to_u32() as usize)),
                Some(pg_sys::Datum::from(-1_i32)),
            ],
        )
    };
    datum.ok_or_else(|| PgVortexError::VortexError(format!("numeric_in returned NULL for '{}'", s)))
}

/// Parse an interval string and return a PostgreSQL `interval` Datum.
///
/// # Safety
/// Must be called from within a valid PostgreSQL memory context.
unsafe fn text_to_interval_datum(s: &str) -> Result<pg_sys::Datum, PgVortexError> {
    let cstr = std::ffi::CString::new(s)
        .map_err(|_| PgVortexError::VortexError("NUL byte in interval string".into()))?;
    // interval_in(cstring, oid, typmod)
    let datum = unsafe {
        pgrx::direct_function_call_as_datum(
            pg_sys::interval_in,
            &[
                Some(pg_sys::Datum::from(cstr.as_ptr() as usize)),
                Some(pg_sys::Datum::from(pg_sys::InvalidOid.to_u32() as usize)),
                Some(pg_sys::Datum::from(-1_i32)),
            ],
        )
    };
    datum.ok_or_else(|| PgVortexError::VortexError(format!("interval_in returned NULL for '{}'", s)))
}

/// Parse a JSON text string and return a PostgreSQL `jsonb` Datum.
///
/// # Safety
/// Must be called from within a valid PostgreSQL memory context.
unsafe fn text_to_jsonb_datum(s: &str) -> Result<pg_sys::Datum, PgVortexError> {
    let cstr = std::ffi::CString::new(s)
        .map_err(|_| PgVortexError::VortexError("NUL byte in jsonb string".into()))?;
    // jsonb_in(cstring)
    let datum = unsafe {
        pgrx::direct_function_call_as_datum(
            pg_sys::jsonb_in,
            &[Some(pg_sys::Datum::from(cstr.as_ptr() as usize))],
        )
    };
    datum.ok_or_else(|| PgVortexError::VortexError(format!("jsonb_in returned NULL for '{}'", s)))
}

/// Parse a UUID canonical string (e.g. "550e8400-e29b-41d4-a716-446655440000") back to a UUID datum.
unsafe fn text_to_uuid_datum(s: &str) -> Result<pg_sys::Datum, PgVortexError> {
    let cstr = std::ffi::CString::new(s)
        .map_err(|_| PgVortexError::VortexError("NUL byte in uuid string".into()))?;
    // uuid_in(cstring) → uuid
    let datum = unsafe {
        pgrx::direct_function_call_as_datum(
            pg_sys::uuid_in,
            &[Some(pg_sys::Datum::from(cstr.as_ptr() as usize))],
        )
    };
    datum.ok_or_else(|| PgVortexError::VortexError(format!("uuid_in returned NULL for '{}'", s)))
}
