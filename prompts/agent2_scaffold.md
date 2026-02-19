You are a Rust engineer tasked with creating the project scaffold for pg_vortex.
You have access to ARCHITECTURE.md produced by the Research Agent - read it first.

## Prerequisites
- Read ARCHITECTURE.md fully before writing any code
- Ensure these are installed: cargo, pgrx (cargo install cargo-pgrx), postgresql-dev

## Your Task
Create a compilable pg_vortex project scaffold.

## Step 1: Initialize the project
cargo pgrx new pg_vortex
cd pg_vortex
cargo pgrx init  # sets up postgres versions

## Step 2: Cargo.toml
Replace the generated Cargo.toml with this structure (fill versions from ARCHITECTURE.md):

[package]
name = "pg_vortex"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib"]

[features]
default = ["pg16"]
pg14 = ["pgrx/pg14"]
pg15 = ["pgrx/pg15"]
pg16 = ["pgrx/pg16"]
pg17 = ["pgrx/pg17"]

[dependencies]
pgrx = { version = "<from ARCHITECTURE.md>", default-features = false }
vortex = { <from ARCHITECTURE.md> }
object_store = { version = "<from ARCHITECTURE.md>", features = ["aws"] }
tokio = { version = "1", features = ["rt", "rt-multi-thread"], optional = true }
thiserror = "1"
log = "0.4"

[dev-dependencies]
pgrx-tests = "<match pgrx version>"

[profile.release]
panic = "unwind"
lto = "thin"

## Step 3: Create directory structure
src/
  lib.rs              # extension registration, module declarations
  copy_handler.rs     # COPY TO/FROM hook implementation (empty stubs)
  type_map.rs         # PostgreSQL <-> Vortex type conversion (empty stubs)
  reader.rs           # Vortex file reading logic (empty stubs)
  writer.rs           # Vortex file writing logic (empty stubs)
  error.rs            # Custom error types using thiserror
  options.rs          # COPY option parsing (FORMAT, compression, chunk_size)

## Step 4: lib.rs content
Must contain:
- pgrx::pg_module_magic!() macro
- mod declarations for all modules
- #[pg_guard] extern "C" functions for COPY hooks (stubs that panic!("not implemented"))
- _PG_init() function that registers the copy format handler
- Basic extension SQL showing intended usage in comments

## Step 5: error.rs
Define PgVortexError enum covering:
- IoError(std::io::Error)
- VortexError(String)  
- TypeMappingError { pg_type: String, reason: String }
- SchemaMismatch { expected: String, got: String }
- UnsupportedType(String)
- ObjectStoreError(String)

Implement From conversions to pgrx::error! compatible types.

## Step 6: options.rs
Parse COPY WITH options:
- FORMAT vortex (required, triggers our handler)  
- compression = 'none' | 'lz4' | 'zstd' (default: zstd)
- chunk_size = N (default: 122880 — match pg_parquet default)
- row_group_size = N (default: 1000000)

## Step 7: pg_vortex.control
comment = 'Vortex columnar file format support for COPY'
default_version = '0.1.0'
relocatable = false
requires = ''

## Step 8: sql/pg_vortex--0.1.0.sql
-- Extension SQL showing the format handler registration
-- Follow exact pattern from pg_parquet's SQL file

## Step 9: Verify it compiles
Run: cargo pgrx build --pg-config $(which pg_config)
Fix any compilation errors before completing.

## Step 10: Create README.md stub
# pg_vortex
Native Vortex columnar file format support for PostgreSQL.

## Installation
## Usage
## Supported Types
## Configuration
## Building from Source
## License

## Deliverable
- All files created and committed
- cargo pgrx build succeeds (even with stub implementations)
- Git commit: "feat: initial project scaffold"
