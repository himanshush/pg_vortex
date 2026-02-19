You are a senior QA engineer writing the complete test suite for pg_vortex.

## Prerequisites
- All previous agents must have completed
- cargo pgrx build must succeed
- Read all source files to understand what's implemented

## Your Task
Write a comprehensive test suite covering correctness, performance, and edge cases.

## Test File Structure

tests/
  integration/
    test_basic_types.sql       # pg_regress tests for core types
    test_null_handling.sql     # NULL in every column type
    test_round_trip.sql        # write then read back
    test_large_file.sql        # 1M+ rows
    test_schema_mismatch.sql   # error cases
    test_s3.sql                # S3 round trip (requires minio)
  benchmarks/
    bench_vs_parquet.sql       # pg_vortex vs pg_parquet comparison

src/
  lib.rs — add #[cfg(test)] pgrx test functions

## Required Test Cases

### 1. Basic Type Round-Trips (test_basic_types.sql)
For each supported type, test that value survives COPY TO then COPY FROM:

-- INT types
CREATE TABLE test_int AS SELECT 
    i::int2, i::int4, i::int8 
FROM generate_series(1, 1000) i;
COPY test_int TO '/tmp/test_int.vortex' (FORMAT vortex);
CREATE TABLE test_int_restored (LIKE test_int);
COPY test_int_restored FROM '/tmp/test_int.vortex' (FORMAT vortex);
SELECT count(*) FROM test_int 
EXCEPT SELECT count(*) FROM test_int_restored; -- should be empty

-- Repeat pattern for: FLOAT4, FLOAT8, TEXT, VARCHAR, BOOL, BYTEA, 
--                     DATE, TIMESTAMP, TIMESTAMPTZ, UUID, JSONB, NUMERIC

### 2. NULL Handling (test_null_handling.sql)
CREATE TABLE test_nulls (
    a int4,
    b text,
    c float8,
    d boolean
);
INSERT INTO test_nulls VALUES 
    (1, 'hello', 1.5, true),
    (NULL, 'world', NULL, false),
    (3, NULL, 3.5, NULL),
    (NULL, NULL, NULL, NULL);

COPY test_nulls TO '/tmp/test_nulls.vortex' (FORMAT vortex);
CREATE TABLE test_nulls_restored (LIKE test_nulls);
COPY test_nulls_restored FROM '/tmp/test_nulls.vortex' (FORMAT vortex);

-- Verify NULL positions are preserved
SELECT * FROM test_nulls 
EXCEPT SELECT * FROM test_nulls_restored; -- must be empty

### 3. Large File Test (test_large_file.sql)
CREATE TABLE big_table AS 
SELECT 
    i::int8 as id,
    (random() * 1000000)::float8 as value,
    md5(i::text) as hash,
    (i % 2 = 0) as flag,
    now() + (i || ' seconds')::interval as ts
FROM generate_series(1, 1000000) i;

\timing on
COPY big_table TO '/tmp/big.vortex' (FORMAT vortex);
COPY big_table TO '/tmp/big.parquet' (FORMAT parquet); -- requires pg_parquet
\timing off

-- Verify row count
CREATE TABLE big_restored (LIKE big_table);
COPY big_restored FROM '/tmp/big.vortex' (FORMAT vortex);
SELECT count(*) FROM big_restored; -- must be 1000000

-- File size comparison (manual check)
-- \! ls -lh /tmp/big.vortex /tmp/big.parquet

### 4. Error Cases (test_schema_mismatch.sql)
-- Wrong column type should error gracefully
CREATE TABLE schema_a (id int4, name text);
CREATE TABLE schema_b (id text, name text); -- id is text not int4

COPY schema_a TO '/tmp/schema_a.vortex' (FORMAT vortex);

-- This should raise an error, not crash PostgreSQL
DO $$
BEGIN
    COPY schema_b FROM '/tmp/schema_a.vortex' (FORMAT vortex);
    RAISE EXCEPTION 'Should have failed';
EXCEPTION WHEN others THEN
    RAISE NOTICE 'Correctly caught error: %', SQLERRM;
END;
$$;

-- Corrupt file should error gracefully
\! echo 'not a vortex file' > /tmp/corrupt.vortex
DO $$
BEGIN
    COPY schema_a FROM '/tmp/corrupt.vortex' (FORMAT vortex);
    RAISE EXCEPTION 'Should have failed';
EXCEPTION WHEN others THEN
    RAISE NOTICE 'Correctly caught corrupt file error: %', SQLERRM;
END;
$$;

### 5. Benchmark (BENCHMARKS.md)
Run these and record results:

Query 1 — Write 1M rows
  pg_parquet: COPY big_table TO '/tmp/bench.parquet' (FORMAT parquet)
  pg_vortex:  COPY big_table TO '/tmp/bench.vortex'  (FORMAT vortex)
  
Query 2 — Read 1M rows  
  pg_parquet: COPY big_restored FROM '/tmp/bench.parquet' (FORMAT parquet)
  pg_vortex:  COPY big_restored FROM '/tmp/bench.vortex'  (FORMAT vortex)

Query 3 — File sizes
  ls -lh /tmp/bench.parquet /tmp/bench.vortex

Record results in BENCHMARKS.md:
| Operation     | pg_parquet | pg_vortex | Difference |
|--------------|------------|-----------|------------|
| Write 1M rows |           |           |            |
| Read 1M rows  |           |           |            |
| File size     |           |           |            |

### 6. Rust Unit Tests (add to src/type_map.rs)
#[cfg(test)]
mod tests {
    // Test every type mapping both directions
    // Test NULL -> None -> NULL round trip
    // Test schema conversion from mock PgTupleDesc
    // Test schema validation: compatible types pass, incompatible fail
}

## CI Setup
Create .github/workflows/test.yml:
- Runs on: ubuntu-latest  
- Matrix: postgresql-version: [15, 16, 17]
- Steps:
  1. Install PostgreSQL
  2. Install Rust + pgrx
  3. cargo pgrx init
  4. cargo pgrx test
  5. Run pg_regress tests

## Deliverable
- All test files created
- cargo pgrx test passes
- BENCHMARKS.md populated with actual measured results
- .github/workflows/test.yml created
- Git commit: "test: add complete test suite and benchmarks"
- Final summary comment in PR describing what works, what's a known limitation
