//! Vortex file writer — COPY TO write path.
//!
//! This module owns the column-major row buffer and drives the async
//! vortex-file write API from the synchronous PostgreSQL COPY hook.

use std::path::Path;
use std::sync::LazyLock;

use futures::stream;
use pgrx::pg_sys;
use tokio::runtime::Runtime;
use vortex_array::IntoArray;
use vortex_array::arrays::StructArray;
use vortex_array::builders::{builder_with_capacity, ArrayBuilder};
use vortex_array::stream::ArrayStreamAdapter;
use vortex_array::validity::Validity;
use vortex_dtype::{DType, FieldNames};
use vortex_error::VortexResult;
use vortex_file::{WriteOptionsSessionExt, register_default_encodings};
use vortex_io::session::RuntimeSessionExt;
use vortex_scalar::Scalar;
use vortex_session::VortexSession;

use crate::error::PgVortexError;
use crate::type_map::{datum_to_scalar, tupdesc_to_struct_dtype};

// ---------------------------------------------------------------------------
// Tokio runtime singleton
// ---------------------------------------------------------------------------

/// A single-threaded Tokio runtime for driving async Vortex I/O calls from
/// the synchronous PostgreSQL COPY hook.  Initialised lazily after fork so
/// that the runtime is created in the worker process, not the postmaster.
pub(crate) static TOKIO_RT: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| panic!("pg_vortex: failed to create tokio runtime: {e}"))
});

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Number of rows to buffer before flushing a chunk to the Vortex file.
const DEFAULT_CHUNK_SIZE: usize = 122_880;

// ---------------------------------------------------------------------------
// ColumnBuffer helper
// ---------------------------------------------------------------------------

/// Per-column buffer that accumulates Scalars row-by-row until flush time.
struct ColumnBuffer {
    dtype: DType,
    scalars: Vec<Scalar>,
}

impl ColumnBuffer {
    fn new(dtype: DType, capacity: usize) -> Self {
        Self {
            scalars: Vec::with_capacity(capacity),
            dtype,
        }
    }

    /// Append one scalar (possibly null) to this column's buffer.
    fn push(&mut self, scalar: Scalar) {
        self.scalars.push(scalar);
    }

    /// Flush the accumulated scalars into a Vortex `ArrayRef`.
    /// Drains the internal buffer.
    fn flush(&mut self) -> Result<vortex_array::ArrayRef, PgVortexError> {
        let capacity = self.scalars.len();
        let mut builder = builder_with_capacity(&self.dtype, capacity);

        for scalar in self.scalars.drain(..) {
            let scalar = if scalar.dtype() != &self.dtype {
                scalar.cast(&self.dtype).map_err(|e| {
                    PgVortexError::VortexError(format!("scalar cast to column dtype: {e}"))
                })?
            } else {
                scalar
            };
            builder.append_scalar(&scalar).map_err(|e| {
                PgVortexError::VortexError(format!("builder append_scalar: {e}"))
            })?;
        }

        let array = builder.finish();
        Ok(array)
    }
}

// ---------------------------------------------------------------------------
// VortexWriter
// ---------------------------------------------------------------------------

/// Buffered column-major writer that accumulates rows and flushes chunks to
/// a local Vortex file.
pub struct VortexWriter {
    /// Path to the output file.
    path: String,

    /// Target number of rows per chunk.
    chunk_size: usize,

    /// Per-column buffers (one entry per non-dropped attribute).
    columns: Vec<ColumnBuffer>,

    /// Column type OIDs (parallel to `columns`), used for datum conversion.
    col_oids: Vec<pg_sys::Oid>,

    /// Ordered field names for building StructArray (parallel to `columns`).
    field_names: FieldNames,

    /// Root DType (DType::Struct) derived from the query tupdesc.
    struct_dtype: DType,

    /// Rows written so far (across all flushed chunks + current buffer).
    rows_written: u64,

    /// Pending flushed chunks waiting to be written.
    /// We collect all chunks and write them in finish() to keep I/O async-free
    /// during row accumulation.
    chunks: Vec<vortex_array::ArrayRef>,
}

impl VortexWriter {
    /// Create a new `VortexWriter` that writes to `path`.
    ///
    /// `tupdesc` must remain valid for the duration of this call (it is used
    /// only during construction to build the schema).
    pub fn new(
        path: &str,
        tupdesc: &pgrx::PgTupleDesc,
        chunk_size: usize,
    ) -> Result<Self, PgVortexError> {
        let struct_dtype = tupdesc_to_struct_dtype(tupdesc)?;

        // Extract field names and per-column dtypes + oids from the tupdesc.
        let mut field_name_vec: Vec<vortex_dtype::FieldName> = Vec::new();
        let mut col_dtypes: Vec<DType> = Vec::new();
        let mut col_oids: Vec<pg_sys::Oid> = Vec::new();

        for i in 0..tupdesc.len() {
            let attr = match tupdesc.get(i) {
                Some(a) => a,
                None => continue,
            };
            if attr.is_dropped() {
                continue;
            }
            let name = attr.name();
            let typoid = attr.atttypid;
            let nullable = !attr.attnotnull;

            let dtype = crate::type_map::pg_type_to_vortex_dtype(typoid, nullable)?;
            field_name_vec.push(vortex_dtype::FieldName::from(name));
            col_dtypes.push(dtype);
            col_oids.push(typoid);
        }

        let field_names: FieldNames = field_name_vec.into_iter().collect();

        // Build per-column buffers.
        let columns = col_dtypes
            .into_iter()
            .map(|dtype| ColumnBuffer::new(dtype, chunk_size))
            .collect();

        Ok(Self {
            path: path.to_owned(),
            chunk_size,
            columns,
            col_oids,
            field_names,
            struct_dtype,
            rows_written: 0,
            chunks: Vec::new(),
        })
    }

    /// Convenience constructor using the default chunk size (122 880 rows).
    pub fn with_default_chunk_size(
        path: &str,
        tupdesc: &pgrx::PgTupleDesc,
    ) -> Result<Self, PgVortexError> {
        Self::new(path, tupdesc, DEFAULT_CHUNK_SIZE)
    }

    /// Write one row from a PostgreSQL TupleTableSlot.
    ///
    /// Accesses attributes via the slot's pre-deformed `tts_values` /
    /// `tts_isnull` arrays.  The caller must call `slot_getallattrs` (or
    /// equivalent deformation) before calling this function.
    ///
    /// # Safety
    /// `slot` must point to a valid, fully-deformed `TupleTableSlot` with
    /// `tts_nvalid >= natts`.  `tupdesc` must be the descriptor for that slot.
    pub unsafe fn write_row_from_slot(
        &mut self,
        slot: *mut pg_sys::TupleTableSlot,
        tupdesc: *mut pg_sys::TupleDescData,
    ) -> Result<(), PgVortexError> {
        let ncols = self.columns.len();
        let natts = unsafe { (*tupdesc).natts } as usize;
        let values_ptr = unsafe { (*slot).tts_values };
        let isnull_ptr = unsafe { (*slot).tts_isnull };

        let mut col_idx = 0usize;
        for att_idx in 0..natts {
            // Check if this attribute is dropped by reading the attribute descriptor.
            let attr_ptr = unsafe { (*tupdesc).attrs.as_ptr().add(att_idx) };
            if unsafe { (*attr_ptr).attisdropped } {
                continue;
            }
            if col_idx >= ncols {
                break;
            }

            let datum = unsafe { *values_ptr.add(att_idx) };
            let isnull = unsafe { *isnull_ptr.add(att_idx) };

            let typoid = self.col_oids[col_idx];
            let scalar = datum_to_scalar(datum, isnull, typoid)?;
            self.columns[col_idx].push(scalar);

            col_idx += 1;
        }

        self.rows_written += 1;

        // Flush when the buffer is full.
        let buffered = self.columns.first().map_or(0, |c| c.scalars.len());
        if buffered >= self.chunk_size {
            self.flush_chunk()?;
        }

        if self.rows_written % 1_000_000 == 0 {
            pgrx::log!("pg_vortex: wrote {}M rows", self.rows_written / 1_000_000);
        }

        Ok(())
    }

    /// Write one row from an SPI HeapTuple via `SPI_getbinval`.
    ///
    /// # Safety
    /// `heap_tuple` and `tupdesc` must be valid for the duration of this call.
    pub unsafe fn write_row_from_heap_tuple(
        &mut self,
        heap_tuple: *mut pg_sys::HeapTupleData,
        tupdesc: *mut pg_sys::TupleDescData,
    ) -> Result<(), PgVortexError> {
        let ncols = self.columns.len();
        let natts = unsafe { (*tupdesc).natts } as usize;
        let mut col_idx = 0usize;

        for att_idx in 0..natts {
            let attr_ptr = unsafe { (*tupdesc).attrs.as_ptr().add(att_idx) };
            if unsafe { (*attr_ptr).attisdropped } {
                continue;
            }
            if col_idx >= ncols {
                break;
            }

            let attnum = (att_idx as i32) + 1; // 1-based
            let mut isnull: bool = false;
            let datum = unsafe {
                pg_sys::SPI_getbinval(heap_tuple, tupdesc, attnum, &mut isnull as *mut bool)
            };

            let typoid = self.col_oids[col_idx];
            let scalar = datum_to_scalar(datum, isnull, typoid)?;
            self.columns[col_idx].push(scalar);

            col_idx += 1;
        }

        self.rows_written += 1;

        let buffered = self.columns.first().map_or(0, |c| c.scalars.len());
        if buffered >= self.chunk_size {
            self.flush_chunk()?;
        }

        if self.rows_written % 1_000_000 == 0 {
            pgrx::log!("pg_vortex: wrote {}M rows", self.rows_written / 1_000_000);
        }

        Ok(())
    }

    /// Flush the current column buffers into a `StructArray` chunk and stage
    /// it for async writing at `finish()` time.
    fn flush_chunk(&mut self) -> Result<(), PgVortexError> {
        if self.columns.is_empty() {
            return Ok(());
        }

        let row_count = self.columns.first().map_or(0, |c| c.scalars.len());
        if row_count == 0 {
            return Ok(());
        }

        // Build one array per column.
        let mut field_arrays: Vec<vortex_array::ArrayRef> =
            Vec::with_capacity(self.columns.len());
        for col in &mut self.columns {
            let arr = col.flush()?;
            field_arrays.push(arr);
        }

        // Build the StructArray for this chunk.
        let struct_array = StructArray::try_new(
            self.field_names.clone(),
            field_arrays,
            row_count,
            Validity::NonNullable,
        )
        .map_err(|e| PgVortexError::VortexError(format!("StructArray::try_new: {e}")))?;

        // Convert to ArrayRef via IntoArray (generated by vtable! macro).
        self.chunks.push(struct_array.into_array());

        Ok(())
    }

    /// Flush any remaining rows and write all staged chunks to the output file.
    /// Returns the total number of rows written.
    pub fn finish(mut self) -> Result<u64, PgVortexError> {
        // Flush any partial final chunk.
        self.flush_chunk()?;

        let rows = self.rows_written;
        let path = self.path.clone();
        let chunks = std::mem::take(&mut self.chunks);
        let struct_dtype = self.struct_dtype.clone();

        TOKIO_RT.block_on(async {
            write_chunks_to_file(&path, struct_dtype, chunks).await
        })?;

        pgrx::log!("pg_vortex: finished writing {} rows to {}", rows, path);
        Ok(rows)
    }
}

// ---------------------------------------------------------------------------
// Async write helper
// ---------------------------------------------------------------------------

/// Write a sequence of `ArrayRef` chunks to a local Vortex file.
///
/// We buffer everything in memory first (`Vec<u8>` implements `VortexWrite`),
/// then write the bytes to disk via `std::fs::write`.  This avoids the
/// `tokio::fs::File` / `futures::AsyncWrite` trait mismatch and keeps the
/// approach simple for a first implementation.
async fn write_chunks_to_file(
    path: &str,
    dtype: DType,
    chunks: Vec<vortex_array::ArrayRef>,
) -> Result<(), PgVortexError> {
    // Ensure parent directory exists.
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(PgVortexError::IoError)?;
        }
    }

    // Build an ArrayStream from the Vec of chunks.
    let results: Vec<VortexResult<vortex_array::ArrayRef>> =
        chunks.into_iter().map(Ok).collect();
    let inner_stream = stream::iter(results);
    let array_stream = ArrayStreamAdapter::new(dtype, inner_stream);

    // Create a VortexSession with all built-in encodings and the tokio runtime handle.
    let mut session = VortexSession::empty().with_tokio();
    register_default_encodings(&mut session);

    // Box the stream to make type inference unambiguous.
    use vortex_array::stream::ArrayStreamExt;
    let boxed_stream = array_stream.boxed();

    // Write to an in-memory buffer (Vec<u8> implements VortexWrite).
    let mut buf: Vec<u8> = Vec::new();
    let _summary: vortex_file::WriteSummary = session
        .write_options()
        .write(&mut buf, boxed_stream)
        .await
        .map_err(|e| PgVortexError::VortexError(format!("vortex write: {e}")))?;

    // Write the buffer to disk (synchronous, but we are inside block_on so
    // this is fine for a first implementation; the file is small enough).
    tokio::fs::write(path, &buf)
        .await
        .map_err(PgVortexError::IoError)?;

    Ok(())
}
