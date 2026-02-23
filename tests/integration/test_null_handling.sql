-- NULL handling tests for pg_vortex
-- Run with: psql -f tests/integration/test_null_handling.sql
-- Verifies that NULL values in every supported type survive a COPY TO / COPY FROM round-trip.

\set ON_ERROR_STOP 1

-- ===========================================================================
-- Mixed-type table with deliberate NULLs in every column
-- ===========================================================================
DROP TABLE IF EXISTS test_nulls CASCADE;
CREATE TABLE test_nulls (
    a int4,
    b text,
    c float8,
    d boolean,
    e timestamp,
    f uuid
);

INSERT INTO test_nulls VALUES
    (1,    'hello', 1.5,  true,  now(), gen_random_uuid()),
    (NULL, 'world', NULL, false, NULL,  gen_random_uuid()),
    (3,    NULL,    3.5,  NULL,  now(), NULL),
    (NULL, NULL,    NULL, NULL,  NULL,  NULL);

COPY test_nulls TO '/tmp/pg_vortex_nulls.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_nulls_restored CASCADE;
CREATE TABLE test_nulls_restored (LIKE test_nulls);
COPY test_nulls_restored FROM '/tmp/pg_vortex_nulls.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_nulls EXCEPT SELECT * FROM test_nulls_restored
        UNION ALL
        SELECT * FROM test_nulls_restored EXCEPT SELECT * FROM test_nulls
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'NULL handling FAILED — rows differ after round-trip';
    ELSE
        RAISE NOTICE 'NULL handling (int4/text/float8/bool/timestamp/uuid): PASSED';
    END IF;
END $$;

-- ===========================================================================
-- All-NULL row for every supported type in a single table
-- ===========================================================================
DROP TABLE IF EXISTS test_all_nulls CASCADE;
CREATE TABLE test_all_nulls (
    col_int2      int2,
    col_int4      int4,
    col_int8      int8,
    col_float4    float4,
    col_float8    float8,
    col_bool      boolean,
    col_text      text,
    col_bytea     bytea,
    col_date      date,
    col_ts        timestamp,
    col_tstz      timestamptz,
    col_uuid      uuid,
    col_jsonb     jsonb,
    col_numeric   numeric
);

INSERT INTO test_all_nulls VALUES (
    NULL, NULL, NULL, NULL, NULL, NULL, NULL,
    NULL, NULL, NULL, NULL, NULL, NULL, NULL
);

COPY test_all_nulls TO '/tmp/pg_vortex_all_nulls.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_all_nulls_restored CASCADE;
CREATE TABLE test_all_nulls_restored (LIKE test_all_nulls);
COPY test_all_nulls_restored FROM '/tmp/pg_vortex_all_nulls.vortex' (FORMAT vortex);

DO $$ BEGIN
    -- The restored table should have exactly 1 row.
    PERFORM 1 FROM test_all_nulls_restored;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'All-NULL row test FAILED — no row restored';
    END IF;

    -- Every column in that row should be NULL.
    IF EXISTS (
        SELECT 1 FROM test_all_nulls_restored
        WHERE col_int2   IS NOT NULL
           OR col_int4   IS NOT NULL
           OR col_int8   IS NOT NULL
           OR col_float4 IS NOT NULL
           OR col_float8 IS NOT NULL
           OR col_bool   IS NOT NULL
           OR col_text   IS NOT NULL
           OR col_bytea  IS NOT NULL
           OR col_date   IS NOT NULL
           OR col_ts     IS NOT NULL
           OR col_tstz   IS NOT NULL
           OR col_uuid   IS NOT NULL
           OR col_jsonb  IS NOT NULL
           OR col_numeric IS NOT NULL
    ) THEN
        RAISE EXCEPTION 'All-NULL row test FAILED — at least one column is not NULL';
    ELSE
        RAISE NOTICE 'All-NULL row (all supported types): PASSED';
    END IF;
END $$;

-- ===========================================================================
-- Spot-check: row count must match after round-trip
-- ===========================================================================
DO $$ BEGIN
    IF (SELECT count(*) FROM test_nulls) <> (SELECT count(*) FROM test_nulls_restored) THEN
        RAISE EXCEPTION 'Row count mismatch after NULL round-trip FAILED';
    ELSE
        RAISE NOTICE 'Row count after NULL round-trip: PASSED';
    END IF;
END $$;

\echo 'All NULL handling tests completed.'
