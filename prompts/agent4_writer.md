You are a Rust engineer implementing the COPY TO (table -> Vortex file) 
write path for pg_vortex.

## Prerequisites
- Read ARCHITECTURE.md fully
- Read src/type_map.rs (Type Mapping Agent output)
- Read src/error.rs and src/options.rs
- Study VortexFileWriter API in the vortex crate

## Your Task
Implement src/writer.rs and the COPY TO hook in src/copy_handler.rs

## writer.rs

pub struct VortexWriter {
    inner: VortexFileWriter<Box<dyn VortexWrite>>, // local or object_store backed
    schema: vortex::Schema,
    chunk_size: usize,
    current_chunk: Vec<Vec<vortex::scalar::Scalar>>, // column-major buffer
    rows_written: u64,
}

impl VortexWriter {
    pub fn new(
        path: &str,               // local path or s3://bucket/key
        tupdesc: &PgTupleDesc,
        options: &CopyOptions,
    ) -> Result<Self, PgVortexError>

    // Called once per row from the COPY hook
    pub fn write_row(
        &mut self,
        slot: *mut pg_sys::TupleTableSlot,
    ) -> Result<(), PgVortexError>

    // Flush current chunk buffer to Vortex file
    fn flush_chunk(&mut self) -> Result<(), PgVortexError>

    // Finalize and close the file - MUST be called
    pub fn finish(mut self) -> Result<u64, PgVortexError> // returns rows written
}

## write_row implementation details
- Extract each column Datum from TupleTableSlot using slot_getattr
- Check for NULL using slot_attisnull  
- Convert Datum to Vortex scalar via type_map::datum_to_vortex_scalar
- Append to column buffers (column-major layout for efficient Array construction)
- When column buffers reach chunk_size rows, call flush_chunk

## flush_chunk implementation details
- For each column buffer, construct a Vortex Array:
  - Use PrimitiveArray::from_vec for numeric types
  - Use VarBinArray or Utf8Array for string types
  - Use BoolArray for boolean
  - Wrap in ChunkedArray if needed
- Combine column arrays into a StructArray
- Write StructArray to VortexFileWriter
- Clear column buffers

## Path handling in new()
Detect path type and create appropriate writer:
- Starts with "s3://" or "gs://" or "az://" -> use object_store
- Otherwise -> use tokio::fs::File or std::fs::File
- For object_store: use object_store::aws::AmazonS3Builder
  Read credentials from env: AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY, AWS_REGION

## copy_handler.rs - COPY TO hook

// This is the entry point called by PostgreSQL's COPY infrastructure
#[pg_guard]
pub extern "C" fn pg_vortex_copy_to(
    relation: pg_sys::Relation,
    /* other COPY params from pg_sys */
) {
    // 1. Parse COPY options from CopyToState
    // 2. Get PgTupleDesc from relation
    // 3. Create VortexWriter
    // 4. Loop: call NextCopyFrom equivalent to get each row
    //    - Convert TupleTableSlot to row
    //    - Call writer.write_row()
    // 5. Call writer.finish()
    // 6. Report row count via elog/notice
}

Follow the exact pattern from pg_parquet's copy_handler.rs for 
the PostgreSQL COPY hook registration and row iteration.

## Error handling
- All errors must go through pgrx::error!() macro (calls PostgreSQL ereport)
- Never panic or use unwrap() in pg_guard functions
- Log progress every 1M rows via pgrx::log!()

## Deliverable
- src/writer.rs fully implemented  
- COPY TO path in src/copy_handler.rs implemented
- cargo pgrx build succeeds
- Manual test: COPY (SELECT 1::int4, 'hello'::text) TO '/tmp/test.vortex' (FORMAT vortex) works
- Git commit: "feat: implement COPY TO vortex write path"
