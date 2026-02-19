You are a Rust engineer implementing the COPY FROM (Vortex file -> table) 
read path for pg_vortex.

## Prerequisites
- Read ARCHITECTURE.md fully  
- Read src/type_map.rs (Type Mapping Agent output)
- Read src/writer.rs (Writer Agent output) for consistency
- Read src/error.rs and src/options.rs
- Study VortexFileReader API in the vortex crate

## Your Task
Implement src/reader.rs and the COPY FROM hook in src/copy_handler.rs

## reader.rs

pub struct VortexReader {
    chunks: Box<dyn Iterator<Item = Result<StructArray, VortexError>>>,
    current_chunk: Option<StructArray>,
    current_row: usize,
    chunk_len: usize,
    schema: vortex::Schema,
    pg_tupdesc_oids: Vec<pg_sys::Oid>, // cached for performance
    rows_read: u64,
}

impl VortexReader {
    pub fn new(
        path: &str,
        tupdesc: &PgTupleDesc,
        options: &CopyOptions,
    ) -> Result<Self, PgVortexError>

    // Returns None when all rows exhausted
    pub fn read_next_row(
        &mut self,
        mcxt: pg_sys::MemoryContext,
    ) -> Result<Option<Vec<Option<pg_sys::Datum>>>, PgVortexError>

    fn advance_chunk(&mut self) -> Result<bool, PgVortexError>
}

## new() implementation details
- Open file (local or object store) same pattern as writer
- Create VortexFileReader
- Read Vortex schema from file header
- Call type_map::validate_vortex_schema_against_tupdesc
  - If schema mismatch: return PgVortexError::SchemaMismatch with details
  - Allow compatible type widening (e.g., I32 -> INT8) with warning
- Initialize chunk iterator

## read_next_row() implementation
- If current_chunk exhausted or None, call advance_chunk()
- If advance_chunk returns false (EOF), return Ok(None)
- Extract current row from current_chunk StructArray:
  - For each column, get the Array for that column
  - Use array.scalar_at(current_row) to get Scalar
  - Convert Scalar to Datum via type_map::vortex_scalar_to_datum
- Increment current_row
- Increment rows_read
- Return Vec<Option<Datum>> (None for NULLs)

## Memory management
- Datums must be allocated in mcxt (PostgreSQL memory context)
- Use pgrx::PgMemoryContexts to switch context before allocation
- VarLen types (text, bytea): must palloc in PostgreSQL memory
- Fixed-size types (int, float): can pass by value

## copy_handler.rs - COPY FROM hook

#[pg_guard]  
pub extern "C" fn pg_vortex_copy_from(
    relation: pg_sys::Relation,
    /* COPY params */
) {
    // 1. Parse options
    // 2. Get PgTupleDesc
    // 3. Get current memory context for Datum allocation
    // 4. Create VortexReader::new()
    // 5. Loop:
    //    a. reader.read_next_row(mcxt)
    //    b. If None: break
    //    c. Convert Vec<Option<Datum>> to TupleTableSlot
    //    d. Call heap_insert or table_tuple_insert to write row
    //    e. Handle indices via ExecInsertIndexTuples if relation has indexes
    // 6. Finalize: UpdateChangedParamSet, CommandCounterIncrement
    // 7. Report rows via elog
}

## Index handling
After inserting rows, update indexes:
- Check if relation has indexes via RelationGetIndexList
- If yes, use estate + result_rel_info pattern (study pg_parquet for this)
- This is critical for correctness - missing index updates causes silent data corruption

## Predicate pushdown (stretch goal, implement if time allows)
If PostgreSQL provides qual expressions via COPY WHERE clause:
- Extract quals from CopyFromState
- Attempt to translate simple quals to Vortex filter expressions
- Pass to VortexFileReader to skip non-matching row groups
- Fall back to PostgreSQL-level filtering if translation fails

## Deliverable
- src/reader.rs fully implemented
- COPY FROM path in src/copy_handler.rs implemented  
- cargo pgrx build succeeds
- Manual test: COPY my_table FROM '/tmp/test.vortex' (FORMAT vortex) works
- Round-trip test: data written by Writer Agent can be read back correctly
- Git commit: "feat: implement COPY FROM vortex read path"
