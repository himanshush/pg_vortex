-- Benchmark: pg_vortex vs pg_parquet
-- Run manually after both extensions are installed.
-- Prerequisites:
--   shared_preload_libraries = 'pg_vortex, pg_parquet'
--   CREATE EXTENSION pg_parquet;  -- if not already installed
--
-- Usage:
--   psql -f tests/benchmarks/bench_vs_parquet.sql

\timing on

-- ===========================================================================
-- Build the benchmark table (1 000 000 rows, mixed types)
-- ===========================================================================
DROP TABLE IF EXISTS bench_table CASCADE;
CREATE TABLE bench_table AS
SELECT
    i::int8                        AS id,
    (random() * 1e6)::float8       AS val,
    md5(i::text)                   AS str,
    (i % 2 = 0)                    AS flag
FROM generate_series(1, 1000000) i;

\echo ''
\echo '=== pg_vortex COPY TO (1M rows) ==='
COPY bench_table TO '/tmp/bench.vortex' (FORMAT vortex);

\echo ''
\echo '=== pg_vortex COPY FROM (1M rows) ==='
DROP TABLE IF EXISTS bench_vortex_restored CASCADE;
CREATE TABLE bench_vortex_restored (LIKE bench_table);
COPY bench_vortex_restored FROM '/tmp/bench.vortex' (FORMAT vortex);

\echo ''
\echo '=== pg_parquet COPY TO (1M rows) — skip if pg_parquet not installed ==='
-- Uncomment the two lines below if pg_parquet is installed:
-- COPY bench_table TO '/tmp/bench.parquet' (FORMAT parquet);

\echo ''
\echo '=== pg_parquet COPY FROM (1M rows) — skip if pg_parquet not installed ==='
-- DROP TABLE IF EXISTS bench_parquet_restored CASCADE;
-- CREATE TABLE bench_parquet_restored (LIKE bench_table);
-- COPY bench_parquet_restored FROM '/tmp/bench.parquet' (FORMAT parquet);

\timing off

-- ===========================================================================
-- Verification
-- ===========================================================================
SELECT
    (SELECT count(*) FROM bench_table)           AS original_rows,
    (SELECT count(*) FROM bench_vortex_restored) AS vortex_restored_rows;

DO $$ BEGIN
    IF (SELECT count(*) FROM bench_vortex_restored) <> 1000000 THEN
        RAISE EXCEPTION 'Benchmark verification FAILED: expected 1000000 rows from vortex, got %',
            (SELECT count(*) FROM bench_vortex_restored);
    ELSE
        RAISE NOTICE 'Benchmark verification: PASSED (1 000 000 rows from vortex)';
    END IF;
END $$;

-- ===========================================================================
-- File size comparison
-- ===========================================================================
\echo ''
\echo '=== File sizes ==='
\! ls -lh /tmp/bench.vortex 2>/dev/null   || echo 'bench.vortex not found'
\! ls -lh /tmp/bench.parquet 2>/dev/null  || echo 'bench.parquet not found (pg_parquet not run)'

\echo ''
\echo 'Benchmark complete. Fill in BENCHMARKS.md with the timing output above.'
