//! PostgreSQL OID <-> Vortex DType type mapping.
//!
//! This module provides bidirectional mapping between PostgreSQL type OIDs and
//! Vortex DTypes, as well as Datum <-> Scalar conversion utilities.

use pgrx::pg_sys;
use pgrx::FromDatum;
use vortex_buffer::Buffer;
use vortex_dtype::{DType, FieldName, Nullability, PType, StructFields};
use vortex_scalar::Scalar;

use crate::error::PgVortexError;

// ---------------------------------------------------------------------------
// Helper: bool -> Nullability
// ---------------------------------------------------------------------------

#[inline]
fn nullability(nullable: bool) -> Nullability {
    if nullable {
        Nullability::Nullable
    } else {
        Nullability::NonNullable
    }
}

// ---------------------------------------------------------------------------
// 3a. pg_type_to_vortex_dtype
// ---------------------------------------------------------------------------

/// Map a PostgreSQL type OID to a Vortex DType.
///
/// `nullable` should be `true` when the column allows NULLs (i.e. `attnotnull == false`).
pub fn pg_type_to_vortex_dtype(
    typoid: pg_sys::Oid,
    nullable: bool,
) -> Result<DType, PgVortexError> {
    let n = nullability(nullable);

    match typoid {
        // --- booleans ---
        pg_sys::BOOLOID => Ok(DType::Bool(n)),

        // --- integers ---
        pg_sys::INT2OID => Ok(DType::Primitive(PType::I16, n)),
        pg_sys::INT4OID => Ok(DType::Primitive(PType::I32, n)),
        pg_sys::INT8OID => Ok(DType::Primitive(PType::I64, n)),

        // --- floats ---
        pg_sys::FLOAT4OID => Ok(DType::Primitive(PType::F32, n)),
        pg_sys::FLOAT8OID => Ok(DType::Primitive(PType::F64, n)),

        // --- OID (unsigned 32-bit integer) ---
        pg_sys::OIDOID => Ok(DType::Primitive(PType::U32, n)),

        // --- numeric/decimal: serialize as string for v0.1 ---
        pg_sys::NUMERICOID => Ok(DType::Utf8(n)),

        // --- text types ---
        pg_sys::TEXTOID | pg_sys::VARCHAROID | pg_sys::NAMEOID | pg_sys::BPCHAROID => {
            Ok(DType::Utf8(n))
        }

        // --- binary ---
        pg_sys::BYTEAOID => Ok(DType::Binary(n)),

        // --- date: days since PG epoch (2000-01-01) stored as i32 ---
        pg_sys::DATEOID => Ok(DType::Primitive(PType::I32, n)),

        // --- timestamp / timestamptz / time: microseconds stored as i64 ---
        pg_sys::TIMESTAMPOID | pg_sys::TIMESTAMPTZOID | pg_sys::TIMEOID => {
            Ok(DType::Primitive(PType::I64, n))
        }

        // --- interval: serialize as string (months component makes i64 lossy) ---
        pg_sys::INTERVALOID => Ok(DType::Utf8(n)),

        // --- uuid: 16-byte binary ---
        pg_sys::UUIDOID => Ok(DType::Utf8(n)),

        // --- json / jsonb: serialize to UTF-8 text ---
        pg_sys::JSONOID | pg_sys::JSONBOID => Ok(DType::Utf8(n)),

        // --- unsupported ---
        other => Err(PgVortexError::UnsupportedType(format!(
            "PostgreSQL OID {} has no Vortex DType mapping",
            other.to_u32()
        ))),
    }
}

// ---------------------------------------------------------------------------
// 3b. vortex_dtype_to_pg_oid (reverse mapping, best-effort)
// ---------------------------------------------------------------------------

/// Map a Vortex DType back to a PostgreSQL type OID.
///
/// This is a best-effort reverse mapping.  Some Vortex types (e.g. `DType::Utf8`)
/// map to multiple PostgreSQL OIDs; we always return the canonical one (`TEXTOID`).
pub fn vortex_dtype_to_pg_oid(dtype: &DType) -> Result<pg_sys::Oid, PgVortexError> {
    match dtype {
        DType::Bool(_) => Ok(pg_sys::BOOLOID),
        DType::Primitive(ptype, _) => match ptype {
            PType::I16 => Ok(pg_sys::INT2OID),
            PType::I32 => Ok(pg_sys::INT4OID),
            PType::I64 => Ok(pg_sys::INT8OID),
            PType::F32 => Ok(pg_sys::FLOAT4OID),
            PType::F64 => Ok(pg_sys::FLOAT8OID),
            PType::U32 => Ok(pg_sys::OIDOID),
            PType::U8 | PType::I8 => Ok(pg_sys::INT2OID),
            PType::U16 => Ok(pg_sys::INT4OID),
            PType::U64 => Ok(pg_sys::INT8OID),
            _ => Err(PgVortexError::UnsupportedType(format!(
                "Vortex PType {:?} has no PostgreSQL OID mapping",
                ptype
            ))),
        },
        DType::Utf8(_) => Ok(pg_sys::TEXTOID),
        DType::Binary(_) => Ok(pg_sys::BYTEAOID),
        DType::Null => Ok(pg_sys::TEXTOID),
        _ => Err(PgVortexError::UnsupportedType(format!(
            "Vortex DType {:?} has no simple PostgreSQL OID mapping",
            dtype
        ))),
    }
}

// ---------------------------------------------------------------------------
// 3c. datum_to_scalar
// ---------------------------------------------------------------------------

/// Convert a PostgreSQL `Datum` + null flag to a Vortex `Scalar`.
///
/// # Safety
/// The caller must ensure `datum` is valid for `typoid` and that pass-by-reference
/// datums remain valid for the duration of this call.
pub fn datum_to_scalar(
    datum: pg_sys::Datum,
    is_null: bool,
    typoid: pg_sys::Oid,
) -> Result<Scalar, PgVortexError> {
    // We always use nullable=true here because we may receive NULLs at runtime.
    let dtype = pg_type_to_vortex_dtype(typoid, true)?;

    if is_null {
        return Ok(Scalar::null(dtype));
    }

    let scalar = match typoid {
        pg_sys::BOOLOID => {
            let val = unsafe { bool::from_datum(datum, false) }.unwrap_or(false);
            Scalar::from(val)
        }

        pg_sys::INT2OID => {
            let val = unsafe { i16::from_datum(datum, false) }.unwrap_or(0);
            Scalar::from(val)
        }

        pg_sys::INT4OID => {
            let val = unsafe { i32::from_datum(datum, false) }.unwrap_or(0);
            Scalar::from(val)
        }

        pg_sys::INT8OID => {
            let val = unsafe { i64::from_datum(datum, false) }.unwrap_or(0);
            Scalar::from(val)
        }

        pg_sys::FLOAT4OID => {
            let val = unsafe { f32::from_datum(datum, false) }.unwrap_or(0.0);
            Scalar::from(val)
        }

        pg_sys::FLOAT8OID => {
            let val = unsafe { f64::from_datum(datum, false) }.unwrap_or(0.0);
            Scalar::from(val)
        }

        pg_sys::OIDOID => {
            // Oid is pass-by-value (u32 internally)
            let raw: u32 = datum.value() as u32;
            Scalar::from(raw)
        }

        pg_sys::NUMERICOID => {
            // NUMERIC has a binary internal format; serialize to text via numeric_out.
            let cstring_datum = unsafe {
                pgrx::direct_function_call_as_datum(
                    pg_sys::numeric_out,
                    &[Some(datum)],
                )
            };
            let val = match cstring_datum {
                Some(d) => unsafe {
                    let ptr = d.value() as *const std::os::raw::c_char;
                    std::ffi::CStr::from_ptr(ptr).to_str().unwrap_or("").to_owned()
                },
                None => String::new(),
            };
            Scalar::from(val)
        }

        pg_sys::TEXTOID | pg_sys::VARCHAROID | pg_sys::NAMEOID | pg_sys::BPCHAROID => {
            let val = unsafe { String::from_datum(datum, false) }.unwrap_or_default();
            Scalar::from(val)
        }

        pg_sys::BYTEAOID => {
            let bytes = unsafe { Vec::<u8>::from_datum(datum, false) }.unwrap_or_default();
            Scalar::from(Buffer::from(bytes))
        }

        pg_sys::DATEOID => {
            // PG date: days since 2000-01-01, stored as i32 pass-by-value
            let val = unsafe { i32::from_datum(datum, false) }.unwrap_or(0);
            Scalar::from(val)
        }

        pg_sys::TIMESTAMPOID | pg_sys::TIMESTAMPTZOID | pg_sys::TIMEOID => {
            // PG timestamp/time: microseconds since epoch, stored as i64 pass-by-value
            let val = unsafe { i64::from_datum(datum, false) }.unwrap_or(0);
            Scalar::from(val)
        }

        pg_sys::INTERVALOID => {
            let val = unsafe { String::from_datum(datum, false) }.unwrap_or_default();
            Scalar::from(val)
        }

        pg_sys::UUIDOID => {
            // UUID datum is a pg_uuid_t (16 raw bytes), NOT a text varlena.
            // Call uuid_out via direct_function_call to get a cstring representation.
            let cstring_datum = unsafe {
                pgrx::direct_function_call_as_datum(
                    pg_sys::uuid_out,
                    &[Some(datum)],
                )
            };
            let val = match cstring_datum {
                Some(d) => unsafe {
                    let ptr = d.value() as *const std::os::raw::c_char;
                    std::ffi::CStr::from_ptr(ptr).to_str().unwrap_or("").to_owned()
                },
                None => String::new(),
            };
            Scalar::from(val)
        }

        pg_sys::JSONOID => {
            // JSON is a text varlena — use String::from_datum directly.
            let val = unsafe { String::from_datum(datum, false) }.unwrap_or_default();
            Scalar::from(val)
        }

        pg_sys::JSONBOID => {
            // JSONB has a binary internal format; serialize to text via jsonb_out.
            let cstring_datum = unsafe {
                pgrx::direct_function_call_as_datum(
                    pg_sys::jsonb_out,
                    &[Some(datum)],
                )
            };
            let val = match cstring_datum {
                Some(d) => unsafe {
                    let ptr = d.value() as *const std::os::raw::c_char;
                    std::ffi::CStr::from_ptr(ptr).to_str().unwrap_or("").to_owned()
                },
                None => String::new(),
            };
            Scalar::from(val)
        }

        other => {
            return Err(PgVortexError::UnsupportedType(format!(
                "PostgreSQL OID {} has no datum_to_scalar implementation",
                other.to_u32()
            )));
        }
    };

    Ok(scalar)
}

// ---------------------------------------------------------------------------
// 3d. tupdesc_to_struct_dtype
// ---------------------------------------------------------------------------

/// Convert a PostgreSQL `PgTupleDesc` to a Vortex `DType::Struct`.
///
/// Each attribute in the tuple descriptor is mapped to a Vortex DType using
/// `pg_type_to_vortex_dtype`. Dropped columns (`attisdropped`) are skipped.
pub fn tupdesc_to_struct_dtype(
    tupdesc: &pgrx::PgTupleDesc,
) -> Result<DType, PgVortexError> {
    let mut field_names: Vec<FieldName> = Vec::new();
    let mut field_dtypes: Vec<DType> = Vec::new();

    for i in 0..tupdesc.len() {
        let attr = tupdesc.get(i).ok_or_else(|| {
            PgVortexError::TypeMappingError {
                pg_type: format!("attr[{}]", i),
                reason: "attribute index out of bounds".to_string(),
            }
        })?;

        // Skip dropped columns
        if attr.is_dropped() {
            continue;
        }

        let name = attr.name();
        let typoid = attr.atttypid;
        // attnotnull == true means NOT NULL constraint, so not nullable
        let nullable = !attr.attnotnull;

        let dtype = pg_type_to_vortex_dtype(typoid, nullable)?;

        field_names.push(FieldName::from(name));
        field_dtypes.push(dtype);
    }

    let struct_fields = StructFields::new(
        field_names.into_iter().collect(),
        field_dtypes,
    );

    Ok(DType::Struct(struct_fields, Nullability::NonNullable))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use vortex_dtype::{DType, Nullability, PType};

    // Known built-in PostgreSQL OID values (stable across versions):
    const BOOLOID_VAL: u32 = 16;
    const INT2OID_VAL: u32 = 21;
    const INT4OID_VAL: u32 = 23;
    const INT8OID_VAL: u32 = 20;
    const FLOAT4OID_VAL: u32 = 700;
    const FLOAT8OID_VAL: u32 = 701;
    const OIDOID_VAL: u32 = 26;
    const NUMERICOID_VAL: u32 = 1700;
    const TEXTOID_VAL: u32 = 25;
    const VARCHAROID_VAL: u32 = 1043;
    const NAMEOID_VAL: u32 = 19;
    const BPCHAROID_VAL: u32 = 1042;
    const BYTEAOID_VAL: u32 = 17;
    const DATEOID_VAL: u32 = 1082;
    const TIMESTAMPOID_VAL: u32 = 1114;
    const TIMESTAMPTZOID_VAL: u32 = 1184;
    const TIMEOID_VAL: u32 = 1083;
    const INTERVALOID_VAL: u32 = 1186;
    const UUIDOID_VAL: u32 = 2950;
    const JSONOID_VAL: u32 = 114;
    const JSONBOID_VAL: u32 = 3802;

    fn oid(val: u32) -> pg_sys::Oid {
        pg_sys::Oid::from(val)
    }

    #[test]
    fn test_bool_nullable() {
        let dtype = pg_type_to_vortex_dtype(oid(BOOLOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Bool(Nullability::Nullable));
    }

    #[test]
    fn test_bool_non_nullable() {
        let dtype = pg_type_to_vortex_dtype(oid(BOOLOID_VAL), false).unwrap();
        assert_eq!(dtype, DType::Bool(Nullability::NonNullable));
    }

    #[test]
    fn test_int2() {
        let dtype = pg_type_to_vortex_dtype(oid(INT2OID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Primitive(PType::I16, Nullability::Nullable));
    }

    #[test]
    fn test_int4() {
        let dtype = pg_type_to_vortex_dtype(oid(INT4OID_VAL), false).unwrap();
        assert_eq!(dtype, DType::Primitive(PType::I32, Nullability::NonNullable));
    }

    #[test]
    fn test_int8() {
        let dtype = pg_type_to_vortex_dtype(oid(INT8OID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Primitive(PType::I64, Nullability::Nullable));
    }

    #[test]
    fn test_float4() {
        let dtype = pg_type_to_vortex_dtype(oid(FLOAT4OID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Primitive(PType::F32, Nullability::Nullable));
    }

    #[test]
    fn test_float8() {
        let dtype = pg_type_to_vortex_dtype(oid(FLOAT8OID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Primitive(PType::F64, Nullability::Nullable));
    }

    #[test]
    fn test_oid_type() {
        let dtype = pg_type_to_vortex_dtype(oid(OIDOID_VAL), false).unwrap();
        assert_eq!(dtype, DType::Primitive(PType::U32, Nullability::NonNullable));
    }

    #[test]
    fn test_numeric() {
        let dtype = pg_type_to_vortex_dtype(oid(NUMERICOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Utf8(Nullability::Nullable));
    }

    #[test]
    fn test_text() {
        let dtype = pg_type_to_vortex_dtype(oid(TEXTOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Utf8(Nullability::Nullable));
    }

    #[test]
    fn test_varchar() {
        let dtype = pg_type_to_vortex_dtype(oid(VARCHAROID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Utf8(Nullability::Nullable));
    }

    #[test]
    fn test_name() {
        let dtype = pg_type_to_vortex_dtype(oid(NAMEOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Utf8(Nullability::Nullable));
    }

    #[test]
    fn test_bpchar() {
        let dtype = pg_type_to_vortex_dtype(oid(BPCHAROID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Utf8(Nullability::Nullable));
    }

    #[test]
    fn test_bytea() {
        let dtype = pg_type_to_vortex_dtype(oid(BYTEAOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Binary(Nullability::Nullable));
    }

    #[test]
    fn test_date() {
        let dtype = pg_type_to_vortex_dtype(oid(DATEOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Primitive(PType::I32, Nullability::Nullable));
    }

    #[test]
    fn test_timestamp() {
        let dtype = pg_type_to_vortex_dtype(oid(TIMESTAMPOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Primitive(PType::I64, Nullability::Nullable));
    }

    #[test]
    fn test_timestamptz() {
        let dtype = pg_type_to_vortex_dtype(oid(TIMESTAMPTZOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Primitive(PType::I64, Nullability::Nullable));
    }

    #[test]
    fn test_time() {
        let dtype = pg_type_to_vortex_dtype(oid(TIMEOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Primitive(PType::I64, Nullability::Nullable));
    }

    #[test]
    fn test_interval() {
        let dtype = pg_type_to_vortex_dtype(oid(INTERVALOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Utf8(Nullability::Nullable));
    }

    #[test]
    fn test_uuid() {
        let dtype = pg_type_to_vortex_dtype(oid(UUIDOID_VAL), true).unwrap();
        // UUID is serialized as canonical UTF-8 string (uuid_out), not raw binary.
        assert_eq!(dtype, DType::Utf8(Nullability::Nullable));
    }

    #[test]
    fn test_json() {
        let dtype = pg_type_to_vortex_dtype(oid(JSONOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Utf8(Nullability::Nullable));
    }

    #[test]
    fn test_jsonb() {
        let dtype = pg_type_to_vortex_dtype(oid(JSONBOID_VAL), true).unwrap();
        assert_eq!(dtype, DType::Utf8(Nullability::Nullable));
    }

    #[test]
    fn test_unsupported_type_returns_error() {
        let result = pg_type_to_vortex_dtype(oid(9_999_999), true);
        assert!(result.is_err());
        match result {
            Err(PgVortexError::UnsupportedType(msg)) => {
                assert!(msg.contains("9999999"), "error message should contain OID: {}", msg);
            }
            other => panic!("expected UnsupportedType, got: {:?}", other),
        }
    }

    // ---------------------------------------------------------------------------
    // Round-trip tests: oid -> dtype -> oid
    // ---------------------------------------------------------------------------

    fn assert_round_trip(oid_val: u32) {
        let o = oid(oid_val);
        let dtype = pg_type_to_vortex_dtype(o, true).expect("forward mapping failed");
        let back = vortex_dtype_to_pg_oid(&dtype).expect("reverse mapping failed");
        // The reverse OID should also be mappable
        pg_type_to_vortex_dtype(back, true).expect("reverse OID should also be mappable");
    }

    #[test]
    fn test_round_trip_bool() {
        assert_round_trip(BOOLOID_VAL);
    }

    #[test]
    fn test_round_trip_int2() {
        assert_round_trip(INT2OID_VAL);
    }

    #[test]
    fn test_round_trip_int4() {
        assert_round_trip(INT4OID_VAL);
    }

    #[test]
    fn test_round_trip_int8() {
        assert_round_trip(INT8OID_VAL);
    }

    #[test]
    fn test_round_trip_float4() {
        assert_round_trip(FLOAT4OID_VAL);
    }

    #[test]
    fn test_round_trip_float8() {
        assert_round_trip(FLOAT8OID_VAL);
    }

    #[test]
    fn test_round_trip_text() {
        assert_round_trip(TEXTOID_VAL);
    }

    #[test]
    fn test_round_trip_bytea() {
        assert_round_trip(BYTEAOID_VAL);
    }

    // ---------------------------------------------------------------------------
    // datum_to_scalar tests (pure logic, no live PG connection needed for null cases)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_datum_to_scalar_null_int4() {
        // is_null=true should always return Scalar::null regardless of datum value
        let datum = pg_sys::Datum::from(0usize);
        let scalar = datum_to_scalar(datum, true, oid(INT4OID_VAL)).unwrap();
        assert!(scalar.is_null());
    }

    #[test]
    fn test_datum_to_scalar_null_text() {
        let datum = pg_sys::Datum::from(0usize);
        let scalar = datum_to_scalar(datum, true, oid(TEXTOID_VAL)).unwrap();
        assert!(scalar.is_null());
    }

    #[test]
    fn test_datum_to_scalar_null_bool() {
        let datum = pg_sys::Datum::from(0usize);
        let scalar = datum_to_scalar(datum, true, oid(BOOLOID_VAL)).unwrap();
        assert!(scalar.is_null());
    }

    #[test]
    fn test_datum_to_scalar_null_float8() {
        let datum = pg_sys::Datum::from(0usize);
        let scalar = datum_to_scalar(datum, true, oid(FLOAT8OID_VAL)).unwrap();
        assert!(scalar.is_null());
    }

    #[test]
    fn test_datum_to_scalar_int4_value() {
        // For pass-by-value types, the value is stored directly in the datum.
        // INT4 is pass-by-value on all supported platforms.
        let val: i32 = 42;
        let datum = pg_sys::Datum::from(val);
        let scalar = datum_to_scalar(datum, false, oid(INT4OID_VAL)).unwrap();
        assert!(!scalar.is_null());
        let pscalar = scalar.as_primitive();
        let extracted: i32 = pscalar.typed_value::<i32>().expect("should be i32");
        assert_eq!(extracted, 42);
    }

    #[test]
    fn test_datum_to_scalar_bool_true() {
        let datum = pg_sys::Datum::from(true);
        let scalar = datum_to_scalar(datum, false, oid(BOOLOID_VAL)).unwrap();
        assert!(!scalar.is_null());
    }

    #[test]
    fn test_datum_to_scalar_bool_false() {
        let datum = pg_sys::Datum::from(false);
        let scalar = datum_to_scalar(datum, false, oid(BOOLOID_VAL)).unwrap();
        assert!(!scalar.is_null());
    }

    #[test]
    fn test_datum_to_scalar_unsupported_oid() {
        let datum = pg_sys::Datum::from(0usize);
        let result = datum_to_scalar(datum, false, oid(9_999_999));
        assert!(result.is_err());
    }

    #[test]
    fn test_datum_to_scalar_int8_value() {
        let val: i64 = 1_000_000_000_000i64;
        let datum = pg_sys::Datum::from(val);
        let scalar = datum_to_scalar(datum, false, oid(INT8OID_VAL)).unwrap();
        assert!(!scalar.is_null());
        let pscalar = scalar.as_primitive();
        let extracted: i64 = pscalar.typed_value::<i64>().expect("should be i64");
        assert_eq!(extracted, 1_000_000_000_000i64);
    }
}
