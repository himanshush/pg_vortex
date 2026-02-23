//! ProcessUtility_hook implementation for intercepting COPY with FORMAT vortex.
//!
//! When PostgreSQL processes a COPY statement, this hook inspects the options
//! list for `format = 'vortex'`.  If found the hook drives its own execution
//! using `VortexWriter`; otherwise it chains to the previously installed hook
//! or PostgreSQL's built-in `standard_ProcessUtility`.

use pgrx::pg_sys;
use pgrx::prelude::*;

use crate::reader::VortexReader;
use crate::writer::VortexWriter;

// ---------------------------------------------------------------------------
// ProcessUtilityContext type alias
// ---------------------------------------------------------------------------

/// The C `ProcessUtilityContext` enum is exposed in pgrx as a module with a
/// `Type` typedef.  Use this alias for clarity.
type PUContext = pg_sys::ProcessUtilityContext::Type;

// ---------------------------------------------------------------------------
// Previous hook storage
// ---------------------------------------------------------------------------

/// The ProcessUtility hook that was installed before us (may be NULL).
/// Only ever read/written from the single PostgreSQL backend thread.
static mut PREV_PROCESS_UTILITY_HOOK: pg_sys::ProcessUtility_hook_type = None;

// ---------------------------------------------------------------------------
// Hook registration (called from _PG_init)
// ---------------------------------------------------------------------------

/// Install `pg_vortex_process_utility` as the active `ProcessUtility_hook`,
/// saving whatever was there before so we can chain to it.
pub fn init_copy_handler() {
    unsafe {
        PREV_PROCESS_UTILITY_HOOK = pg_sys::ProcessUtility_hook;
        pg_sys::ProcessUtility_hook = Some(pg_vortex_process_utility);
    }
    pgrx::log!("pg_vortex: ProcessUtility hook registered");
}

// ---------------------------------------------------------------------------
// The hook itself
// ---------------------------------------------------------------------------

/// PostgreSQL `ProcessUtility_hook` implementation.
///
/// Intercepts COPY statements that carry `FORMAT vortex` and handles them
/// ourselves.  All other statements are forwarded to the previous hook or to
/// `standard_ProcessUtility`.
#[pg_guard]
pub unsafe extern "C-unwind" fn pg_vortex_process_utility(
    pstmt: *mut pg_sys::PlannedStmt,
    query_string: *const std::os::raw::c_char,
    read_only_tree: bool,
    context: PUContext,
    params: pg_sys::ParamListInfo,
    query_env: *mut pg_sys::QueryEnvironment,
    dest: *mut pg_sys::DestReceiver,
    qc: *mut pg_sys::QueryCompletion,
) {
    let utility_stmt = unsafe { (*pstmt).utilityStmt };

    if !utility_stmt.is_null()
        && unsafe { (*utility_stmt).type_ } == pg_sys::NodeTag::T_CopyStmt
    {
        let copy_stmt = utility_stmt as *mut pg_sys::CopyStmt;

        if unsafe { copy_stmt_has_vortex_format(copy_stmt) } {
            if unsafe { (*copy_stmt).is_from } {
                unsafe { handle_copy_from(copy_stmt) };
            } else {
                unsafe { handle_copy_to(copy_stmt) };
            }
            return;
        }
    }

    // Not a vortex COPY — chain to previous hook or standard handler.
    unsafe {
        chain_to_previous(
            pstmt,
            query_string,
            read_only_tree,
            context,
            params,
            query_env,
            dest,
            qc,
        );
    }
}

// ---------------------------------------------------------------------------
// Format detection
// ---------------------------------------------------------------------------

/// Return `true` if `copy_stmt` has `FORMAT vortex` in its options list.
///
/// The options list is a `List *` of `DefElem *` nodes.  We walk it by
/// indexing into `(*options).elements[i].ptr_value` to get `*DefElem`.
unsafe fn copy_stmt_has_vortex_format(copy_stmt: *mut pg_sys::CopyStmt) -> bool {
    let options: *mut pg_sys::List = unsafe { (*copy_stmt).options };
    if options.is_null() {
        return false;
    }

    let length = unsafe { (*options).length };
    if length <= 0 {
        return false;
    }

    let elements = unsafe { (*options).elements };
    if elements.is_null() {
        return false;
    }

    for i in 0..(length as usize) {
        // Each element is a ListCell union; for a pointer list, use ptr_value.
        let cell = unsafe { (*elements.add(i)).ptr_value } as *mut pg_sys::DefElem;
        if cell.is_null() {
            continue;
        }

        let defname_ptr = unsafe { (*cell).defname };
        if defname_ptr.is_null() {
            continue;
        }

        let defname = unsafe { std::ffi::CStr::from_ptr(defname_ptr) }
            .to_str()
            .unwrap_or("");

        if defname.eq_ignore_ascii_case("format") {
            // defGetString resolves the string value of the DefElem arg.
            let val_cstr = unsafe { pg_sys::defGetString(cell) };
            if val_cstr.is_null() {
                continue;
            }
            let val = unsafe { std::ffi::CStr::from_ptr(val_cstr) }
                .to_str()
                .unwrap_or("");

            if val.eq_ignore_ascii_case("vortex") {
                return true;
            }
        }
    }

    false
}

// ---------------------------------------------------------------------------
// COPY TO handler
// ---------------------------------------------------------------------------

/// Handle `COPY (query | table) TO 'path' WITH (FORMAT vortex)`.
unsafe fn handle_copy_to(copy_stmt: *mut pg_sys::CopyStmt) {
    // --- Extract destination path ---
    let filename = unsafe { (*copy_stmt).filename };
    if filename.is_null() {
        pgrx::error!(
            "pg_vortex: COPY TO vortex requires a file path (STDOUT is not supported)"
        );
    }
    let path = unsafe { std::ffi::CStr::from_ptr(filename) }
        .to_str()
        .unwrap_or_else(|_| pgrx::error!("pg_vortex: invalid UTF-8 in COPY TO path"));

    // --- Build the query string ---
    let query_string: String = unsafe { build_copy_to_query(copy_stmt) };

    pgrx::log!("pg_vortex: COPY TO '{}' executing: {}", path, &query_string);

    // --- SPI connect ---
    let spi_ret = unsafe { pg_sys::SPI_connect() };
    if spi_ret != pg_sys::SPI_OK_CONNECT as i32 {
        pgrx::error!("pg_vortex: SPI_connect failed with code {}", spi_ret);
    }

    // --- Execute the query ---
    let query_cstring = match std::ffi::CString::new(query_string.as_str()) {
        Ok(s) => s,
        Err(_) => {
            unsafe { pg_sys::SPI_finish() };
            pgrx::error!("pg_vortex: NUL byte in query string");
        }
    };

    let exec_ret = unsafe {
        pg_sys::SPI_execute(
            query_cstring.as_ptr(),
            true, // read-only
            0,    // fetch all rows
        )
    };

    if exec_ret != pg_sys::SPI_OK_SELECT as i32 {
        unsafe { pg_sys::SPI_finish() };
        pgrx::error!(
            "pg_vortex: SPI_execute failed (code {}) for: {}",
            exec_ret,
            query_string
        );
    }

    // --- Iterate rows ---
    let tuptable = unsafe { pg_sys::SPI_tuptable };
    if tuptable.is_null() {
        unsafe { pg_sys::SPI_finish() };
        pgrx::notice!("pg_vortex: query returned no rows; wrote 0 rows to '{}'", path);
        return;
    }

    let tupdesc_ptr = unsafe { (*tuptable).tupdesc };
    if tupdesc_ptr.is_null() {
        unsafe { pg_sys::SPI_finish() };
        pgrx::error!("pg_vortex: SPI_tuptable has NULL tupdesc");
    }

    // Build a pgrx PgTupleDesc to create VortexWriter (does not take ownership).
    let tupdesc = unsafe { pgrx::PgTupleDesc::from_pg_unchecked(tupdesc_ptr) };

    let mut writer = match VortexWriter::with_default_chunk_size(path, &tupdesc) {
        Ok(w) => w,
        Err(e) => {
            drop(tupdesc);
            unsafe { pg_sys::SPI_finish() };
            pgrx::error!("pg_vortex: failed to create VortexWriter: {}", e);
        }
    };
    drop(tupdesc); // release the PgTupleDesc borrow; use raw ptr below

    let proc_count = unsafe { pg_sys::SPI_processed };

    for i in 0..proc_count {
        let heap_tuple = unsafe { *(*tuptable).vals.add(i as usize) };
        if heap_tuple.is_null() {
            continue;
        }

        if let Err(e) = unsafe { writer.write_row_from_heap_tuple(heap_tuple, tupdesc_ptr) } {
            unsafe { pg_sys::SPI_finish() };
            pgrx::error!("pg_vortex: write_row failed at row {}: {}", i, e);
        }
    }

    // --- Finish and write the file ---
    let rows = match writer.finish() {
        Ok(r) => r,
        Err(e) => {
            unsafe { pg_sys::SPI_finish() };
            pgrx::error!("pg_vortex: VortexWriter::finish failed: {}", e);
        }
    };

    unsafe { pg_sys::SPI_finish() };

    pgrx::notice!("pg_vortex: wrote {} row(s) to '{}'", rows, path);
}

// ---------------------------------------------------------------------------
// Query builder
// ---------------------------------------------------------------------------

/// Build the SQL query string for the rows to export.
///
/// - If the `CopyStmt` has a `query` node: deparse it via `pg_get_querydef`.
/// - If it has a `relation`: generate `SELECT * FROM <table>` (or with column list).
unsafe fn build_copy_to_query(copy_stmt: *mut pg_sys::CopyStmt) -> String {
    let query_node = unsafe { (*copy_stmt).query };

    if !query_node.is_null() {
        // The CopyStmt carries a parsed Query node (e.g. COPY (SELECT ...) TO ...).
        let deparsed =
            unsafe { pg_sys::pg_get_querydef(query_node as *mut pg_sys::Query, false) };
        if !deparsed.is_null() {
            let s = unsafe { std::ffi::CStr::from_ptr(deparsed) }
                .to_str()
                .unwrap_or_else(|_| pgrx::error!("pg_vortex: invalid UTF-8 in deparsed query"))
                .to_owned();
            return s;
        }
    }

    // Relation-based COPY: COPY table TO ...
    let relation = unsafe { (*copy_stmt).relation };
    if !relation.is_null() {
        let relname_ptr = unsafe { (*relation).relname };
        let relname: &str = if relname_ptr.is_null() {
            pgrx::error!("pg_vortex: CopyStmt has NULL relation name")
        } else {
            unsafe { std::ffi::CStr::from_ptr(relname_ptr) }
                .to_str()
                .unwrap_or_else(|_| pgrx::error!("pg_vortex: invalid UTF-8 in relation name"))
        };

        // Check for column list.
        let attlist = unsafe { (*copy_stmt).attlist };
        if !attlist.is_null() && unsafe { (*attlist).length } > 0 {
            let mut cols: Vec<String> = Vec::new();
            let len = unsafe { (*attlist).length } as usize;
            let elements = unsafe { (*attlist).elements };

            for i in 0..len {
                if elements.is_null() {
                    break;
                }
                let node = unsafe { (*elements.add(i)).ptr_value } as *mut pg_sys::Node;
                if !node.is_null()
                    && unsafe { (*node).type_ } == pg_sys::NodeTag::T_String
                {
                    let sval = unsafe { (*(node as *mut pg_sys::String)).sval };
                    if !sval.is_null() {
                        let col = unsafe { std::ffi::CStr::from_ptr(sval) }
                            .to_str()
                            .unwrap_or("?")
                            .to_owned();
                        cols.push(format!("\"{}\"", col));
                    }
                }
            }
            if !cols.is_empty() {
                return format!("SELECT {} FROM \"{}\"", cols.join(", "), relname);
            }
        }

        return format!("SELECT * FROM \"{}\"", relname);
    }

    pgrx::error!("pg_vortex: CopyStmt has neither query nor relation");
}

// ---------------------------------------------------------------------------
// COPY FROM handler
// ---------------------------------------------------------------------------

/// Handle `COPY table FROM 'path' WITH (FORMAT vortex)`.
unsafe fn handle_copy_from(copy_stmt: *mut pg_sys::CopyStmt) {
    // --- Extract source path ---
    let filename = unsafe { (*copy_stmt).filename };
    if filename.is_null() {
        pgrx::error!(
            "pg_vortex: COPY FROM vortex requires a file path (STDIN is not supported)"
        );
    }
    let path = unsafe { std::ffi::CStr::from_ptr(filename) }
        .to_str()
        .unwrap_or_else(|_| pgrx::error!("pg_vortex: invalid UTF-8 in COPY FROM path"));

    // --- Extract relation ---
    let relation_node = unsafe { (*copy_stmt).relation };
    if relation_node.is_null() {
        pgrx::error!("pg_vortex: COPY FROM vortex requires a table name");
    }

    // Resolve the relation OID from the RangeVar.
    let relid = unsafe {
        pg_sys::RangeVarGetRelidExtended(
            relation_node,
            pg_sys::RowExclusiveLock as pg_sys::LOCKMODE,
            0, // no flags
            None,
            std::ptr::null_mut(),
        )
    };

    if relid == pg_sys::InvalidOid {
        pgrx::error!("pg_vortex: could not find relation for COPY FROM");
    }

    pgrx::log!("pg_vortex: COPY FROM '{}' into relation OID {}", path, relid.to_u32());

    // --- Open the relation with RowExclusiveLock ---
    let rel = unsafe { pg_sys::table_open(relid, pg_sys::RowExclusiveLock as pg_sys::LOCKMODE) };
    if rel.is_null() {
        pgrx::error!("pg_vortex: table_open returned NULL for OID {}", relid.to_u32());
    }

    // --- Get the tuple descriptor from the relation ---
    let tupdesc_raw = unsafe { (*rel).rd_att };
    if tupdesc_raw.is_null() {
        unsafe { pg_sys::table_close(rel, pg_sys::RowExclusiveLock as pg_sys::LOCKMODE) };
        pgrx::error!("pg_vortex: relation has NULL tuple descriptor");
    }

    // Build a pgrx PgTupleDesc (does not take ownership; raw ptr remains valid).
    let tupdesc = unsafe { pgrx::PgTupleDesc::from_pg_unchecked(tupdesc_raw) };

    // --- Create the VortexReader ---
    let mut reader = match VortexReader::new(path, &tupdesc) {
        Ok(r) => r,
        Err(e) => {
            drop(tupdesc);
            unsafe { pg_sys::table_close(rel, pg_sys::RowExclusiveLock as pg_sys::LOCKMODE) };
            pgrx::error!("pg_vortex: failed to open vortex file '{}': {}", path, e);
        }
    };

    let total_rows = reader.total_rows();
    pgrx::log!(
        "pg_vortex: COPY FROM '{}': {} rows to insert",
        path,
        total_rows
    );

    // --- Create a virtual TupleTableSlot for insertion ---
    let slot = unsafe {
        pg_sys::MakeSingleTupleTableSlot(tupdesc_raw, &pg_sys::TTSOpsVirtual)
    };
    if slot.is_null() {
        drop(tupdesc);
        unsafe { pg_sys::table_close(rel, pg_sys::RowExclusiveLock as pg_sys::LOCKMODE) };
        pgrx::error!("pg_vortex: MakeSingleTupleTableSlot failed");
    }

    // Determine the number of live (non-dropped) attributes.
    let natts = unsafe { (*tupdesc_raw).natts } as usize;

    // Pre-allocate values/isnull arrays.
    let mut values: Vec<pg_sys::Datum> = vec![pg_sys::Datum::from(0usize); natts];
    let mut isnull: Vec<bool> = vec![true; natts];

    // CommandId for the insert.
    let cid = unsafe { pg_sys::GetCurrentCommandId(true) };

    let mut rows_inserted: u64 = 0;
    let increment_interval: u64 = 1_000;

    // --- Row insertion loop ---
    loop {
        let row = match reader.read_next_row() {
            Ok(Some(r)) => r,
            Ok(None) => break,
            Err(e) => {
                unsafe {
                    pg_sys::ExecDropSingleTupleTableSlot(slot);
                    pg_sys::table_close(rel, pg_sys::RowExclusiveLock as pg_sys::LOCKMODE);
                }
                pgrx::error!(
                    "pg_vortex: error reading row {} from '{}': {}",
                    rows_inserted,
                    path,
                    e
                );
            }
        };

        // Map row values into the values/isnull arrays, skipping dropped columns.
        let mut col_idx = 0usize;
        for att_idx in 0..natts {
            let attr_ptr = unsafe { (*tupdesc_raw).attrs.as_ptr().add(att_idx) };
            if unsafe { (*attr_ptr).attisdropped } {
                isnull[att_idx] = true;
                continue;
            }
            if col_idx < row.len() {
                values[att_idx] = row[col_idx].0;
                isnull[att_idx] = row[col_idx].1;
                col_idx += 1;
            } else {
                isnull[att_idx] = true;
            }
        }

        // Fill the virtual tuple slot.
        unsafe {
            // Clear previous tuple before storing new one — ExecStoreVirtualTuple
            // requires TTS_EMPTY(slot). ExecClearTuple is an inline C function so
            // we call the slot ops clear function directly, which is equivalent.
            if let Some(clear_fn) = (*(*slot).tts_ops).clear {
                clear_fn(slot);
            } else {
                // Fallback: set TTS_FLAG_EMPTY directly (safe for virtual slots)
                (*slot).tts_flags |= pg_sys::TTS_FLAG_EMPTY as u16;
                (*slot).tts_nvalid = 0;
            }
            // Copy values into the slot's tts_values/tts_isnull arrays.
            let tts_values = (*slot).tts_values;
            let tts_isnull = (*slot).tts_isnull;
            for i in 0..natts {
                *tts_values.add(i) = values[i];
                *tts_isnull.add(i) = isnull[i];
            }
            // Mark all attributes as valid.
            (*slot).tts_nvalid = natts as pg_sys::AttrNumber;
            // Mark the slot as containing a virtual tuple.
            pg_sys::ExecStoreVirtualTuple(slot);
        }

        // Insert the tuple.
        unsafe {
            pg_sys::simple_table_tuple_insert(rel, slot);
        }

        rows_inserted += 1;

        // Periodically increment the command counter to allow visibility of inserts.
        if rows_inserted % increment_interval == 0 {
            unsafe { pg_sys::CommandCounterIncrement() };
        }

        if rows_inserted > 0 && rows_inserted % 1_000_000 == 0 {
            pgrx::log!(
                "pg_vortex: inserted {}M rows from '{}'",
                rows_inserted / 1_000_000,
                path
            );
        }
    }

    // Final command counter increment.
    unsafe { pg_sys::CommandCounterIncrement() };

    // --- Cleanup ---
    unsafe {
        pg_sys::ExecDropSingleTupleTableSlot(slot);
        pg_sys::table_close(rel, pg_sys::NoLock as pg_sys::LOCKMODE);
    }

    drop(tupdesc);

    pgrx::notice!(
        "pg_vortex: COPY FROM '{}' inserted {} row(s)",
        path,
        rows_inserted
    );
}

// ---------------------------------------------------------------------------
// Chain to previous hook
// ---------------------------------------------------------------------------

#[inline]
unsafe fn chain_to_previous(
    pstmt: *mut pg_sys::PlannedStmt,
    query_string: *const std::os::raw::c_char,
    read_only_tree: bool,
    context: PUContext,
    params: pg_sys::ParamListInfo,
    query_env: *mut pg_sys::QueryEnvironment,
    dest: *mut pg_sys::DestReceiver,
    qc: *mut pg_sys::QueryCompletion,
) {
    unsafe {
        if let Some(prev) = PREV_PROCESS_UTILITY_HOOK {
            prev(
                pstmt,
                query_string,
                read_only_tree,
                context,
                params,
                query_env,
                dest,
                qc,
            );
        } else {
            pg_sys::standard_ProcessUtility(
                pstmt,
                query_string,
                read_only_tree,
                context,
                params,
                query_env,
                dest,
                qc,
            );
        }
    }
}
