You are a Rust engineer implementing the type system bridge between 
PostgreSQL and Vortex for pg_vortex.

## Prerequisites
- Read ARCHITECTURE.md
- Read src/error.rs (already created by Scaffold Agent)
- Study vortex::dtype module: DType, PType, StructDType, ListDType

## Your Task
Implement src/type_map.rs completely with full test coverage.

## Core Trait to Implement

pub trait VortexTypeMapper {
    fn to_vortex_dtype(pg_typoid: pg_sys::Oid, nullable: bool) -> Result<DType, PgVortexError>;
    fn from_vortex_dtype(dtype: &DType) -> Result<pg_sys::Oid, PgVortexError>;
}

## Required Type Mappings

### Numeric Types
| PostgreSQL Type | OID Constant        | Vortex DType                        |
|----------------|---------------------|-------------------------------------|
| INT2 / SMALLINT | pg_sys::INT2OID    | DType::Primitive(PType::I16, null)  |
| INT4 / INTEGER  | pg_sys::INT4OID    | DType::Primitive(PType::I32, null)  |
| INT8 / BIGINT   | pg_sys::INT8OID    | DType::Primitive(PType::I64, null)  |
| FLOAT4 / REAL   | pg_sys::FLOAT4OID  | DType::Primitive(PType::F32, null)  |
| FLOAT8          | pg_sys::FLOAT8OID  | DType::Primitive(PType::F64, null)  |
| NUMERIC         | pg_sys::NUMERICOID | DType::Utf8(null) — serialize as string for v0.1 |
| OID             | pg_sys::OIDOID     | DType::Primitive(PType::U32, null)  |

### String Types
| PostgreSQL Type | Vortex DType  |
|----------------|---------------|
| TEXT           | DType::Utf8   |
| VARCHAR(n)     | DType::Utf8   |
| CHAR(n)        | DType::Utf8   |
| NAME           | DType::Utf8   |
| BPCHAR         | DType::Utf8   |

### Boolean
| PostgreSQL Type | Vortex DType |
|----------------|--------------|
| BOOL           | DType::Bool  |

### Binary
| PostgreSQL Type | Vortex DType   |
|----------------|----------------|
| BYTEA          | DType::Binary  |

### Date/Time (store as epoch integers with metadata)
| PostgreSQL Type        | Vortex DType                       | Notes                    |
|-----------------------|------------------------------------|--------------------------|
| DATE                  | DType::Primitive(PType::I32, null) | days since 2000-01-01    |
| TIMESTAMP             | DType::Primitive(PType::I64, null) | microseconds since epoch |
| TIMESTAMPTZ           | DType::Primitive(PType::I64, null) | microseconds since epoch, UTC |
| TIME                  | DType::Primitive(PType::I64, null) | microseconds since midnight |
| INTERVAL              | DType::Utf8(null)                  | serialize as string v0.1 |

### Special Types
| PostgreSQL Type | Vortex DType  | Notes                        |
|----------------|---------------|------------------------------|
| UUID           | DType::Binary | 16 bytes fixed                |
| JSONB          | DType::Utf8   | serialize to JSON string     |
| JSON           | DType::Utf8   | serialize to JSON string     |

### Array Types
| PostgreSQL Type | Vortex DType                              |
|----------------|-------------------------------------------|
| INT4[]         | DType::List(Box::new(inner_dtype), null)  |
| TEXT[]         | DType::List(Box::new(DType::Utf8), null)  |
| Any[]          | DType::List(Box::new(element_dtype), null)|

## Datum Conversion Functions
Also implement in type_map.rs:

// Convert a PostgreSQL Datum to a Vortex scalar value
pub fn datum_to_vortex_scalar(
    datum: Option<pg_sys::Datum>, 
    typoid: pg_sys::Oid,
) -> Result<vortex::scalar::Scalar, PgVortexError>

// Convert a Vortex scalar back to a PostgreSQL Datum
pub fn vortex_scalar_to_datum(
    scalar: &vortex::scalar::Scalar,
    typoid: pg_sys::Oid,
    mcxt: pg_sys::MemoryContext,
) -> Result<Option<pg_sys::Datum>, PgVortexError>

## Schema Conversion
pub fn pg_tuple_desc_to_vortex_schema(
    tupdesc: &pgrx::PgTupleDesc,
) -> Result<vortex::Schema, PgVortexError>

pub fn validate_vortex_schema_against_tupdesc(
    vortex_schema: &vortex::Schema,
    tupdesc: &pgrx::PgTupleDesc,
) -> Result<(), PgVortexError>

## Tests Required (in #[cfg(test)] module)
Write unit tests for EVERY type mapping covering:
- Nullable variant (Option::None -> NULL handling)
- Non-null round trip (datum -> vortex scalar -> datum equality)
- Schema conversion from a multi-column PgTupleDesc
- Unsupported type returns PgVortexError::UnsupportedType

## Deliverable
- src/type_map.rs fully implemented and tested
- cargo test passes for all type_map tests
- Git commit: "feat: implement postgres <-> vortex type mapping"
