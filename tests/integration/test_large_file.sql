-- Large file round-trip test for pg_vortex (1 000 000 rows)
-- Run with: psql -f tests/integration/test_large_file.sql
-- Expected: 1000000 rows restored, timing printed for both directions.

\set ON_ERROR_STOP 1
\timing on

-- ===========================================================================
-- Build a 1M-row table covering the most common types
-- ===========================================================================
DROP TABLE IF EXISTS big_table CASCADE;
CREATE TABLE big_table AS
SELECT
    i::int8                                                         AS id,
    (random() * 1000000)::float8                                    AS value,
    md5(i::text)                                                    AS hash,
    (i % 2 = 0)                                                     AS flag,
    (timestamp '2020-01-01' + (i || ' seconds')::interval)::timestamp AS ts
FROM generate_series(1, 1000000) i;

\echo 'Table created: 1 000 000 rows.'

-- ===========================================================================
-- COPY TO
-- ===========================================================================
\echo 'Starting COPY TO...'
COPY big_table TO '/tmp/pg_vortex_big.vortex' (FORMAT vortex);
\echo 'COPY TO complete.'

-- ===========================================================================
-- COPY FROM
-- ===========================================================================
DROP TABLE IF EXISTS big_restored CASCADE;
CREATE TABLE big_restored (LIKE big_table);

\echo 'Starting COPY FROM...'
COPY big_restored FROM '/tmp/pg_vortex_big.vortex' (FORMAT vortex);
\echo 'COPY FROM complete.'

-- ===========================================================================
-- Verification
-- ===========================================================================
SELECT count(*) AS restored_rows FROM big_restored;
-- Must be 1000000

DO $$ BEGIN
    IF (SELECT count(*) FROM big_restored) <> 1000000 THEN
        RAISE EXCEPTION 'Large file test FAILED: expected 1000000 rows, got %',
            (SELECT count(*) FROM big_restored);
    ELSE
        RAISE NOTICE 'Large file round-trip: PASSED (1 000 000 rows)';
    END IF;
END $$;

-- Spot-check a handful of rows by id to confirm data integrity.
DO $$ DECLARE
    orig_hash  text;
    rest_hash  text;
BEGIN
    SELECT hash INTO orig_hash FROM big_table    WHERE id = 500000;
    SELECT hash INTO rest_hash FROM big_restored WHERE id = 500000;
    IF orig_hash IS DISTINCT FROM rest_hash THEN
        RAISE EXCEPTION 'Large file spot-check FAILED at id=500000: orig=%, restored=%',
            orig_hash, rest_hash;
    ELSE
        RAISE NOTICE 'Large file spot-check id=500000: PASSED';
    END IF;
END $$;

\timing off

-- Print file size for reference
\! ls -lh /tmp/pg_vortex_big.vortex

\echo 'Large file tests completed.'
