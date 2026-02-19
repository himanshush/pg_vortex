use thiserror::Error;

#[derive(Debug, Error)]
pub enum PgVortexError {
    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),

    #[error("Vortex error: {0}")]
    VortexError(String),

    #[error("Type mapping error: pg_type={pg_type}, reason={reason}")]
    TypeMappingError { pg_type: String, reason: String },

    #[error("Schema mismatch: expected={expected}, got={got}")]
    SchemaMismatch { expected: String, got: String },

    #[error("Unsupported type: {0}")]
    UnsupportedType(String),

    #[error("Object store error: {0}")]
    ObjectStoreError(String),
}
