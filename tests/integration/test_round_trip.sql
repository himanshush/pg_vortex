-- Multi-column mixed-type round-trip tests for pg_vortex
-- Run with: psql -f tests/integration/test_round_trip.sql

\set ON_ERROR_STOP 1

-- ===========================================================================
-- Mixed-type table (int4, float8, text, bool, timestamp, uuid) — 10 000 rows
-- ===========================================================================
DROP TABLE IF EXISTS test_mixed CASCADE;
CREATE TABLE test_mixed AS SELECT
    i::int4                       AS id,
    (random() * 1e6)::float8      AS value,
    md5(i::text)                  AS hash,
    (i % 2 = 0)                   AS flag,
    now()::timestamp              AS created_at,
    gen_random_uuid()             AS uid
FROM generate_series(1, 10000) i;

COPY test_mixed TO '/tmp/pg_vortex_mixed.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_mixed_restored CASCADE;
CREATE TABLE test_mixed_restored (LIKE test_mixed);
COPY test_mixed_restored FROM '/tmp/pg_vortex_mixed.vortex' (FORMAT vortex);

-- Row count check
SELECT
    (SELECT count(*) FROM test_mixed)          AS original_count,
    (SELECT count(*) FROM test_mixed_restored) AS restored_count,
    CASE
        WHEN (SELECT count(*) FROM test_mixed) = (SELECT count(*) FROM test_mixed_restored)
        THEN 'PASSED'
        ELSE 'FAILED'
    END AS row_count_check;

DO $$ BEGIN
    IF (SELECT count(*) FROM test_mixed) <> (SELECT count(*) FROM test_mixed_restored) THEN
        RAISE EXCEPTION 'Mixed round-trip row count FAILED';
    END IF;
END $$;

-- Content diff check
DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT id, hash, flag FROM test_mixed
        EXCEPT
        SELECT id, hash, flag FROM test_mixed_restored
        UNION ALL
        SELECT id, hash, flag FROM test_mixed_restored
        EXCEPT
        SELECT id, hash, flag FROM test_mixed
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'Mixed round-trip content check FAILED (id/hash/flag differ)';
    ELSE
        RAISE NOTICE 'Mixed round-trip (id/hash/flag): PASSED';
    END IF;
END $$;

-- ===========================================================================
-- All supported types in a single table — smaller dataset for exactness
-- ===========================================================================
DROP TABLE IF EXISTS test_all_types CASCADE;
CREATE TABLE test_all_types AS SELECT
    i::int2                                                      AS col_int2,
    i::int4                                                      AS col_int4,
    i::int8                                                      AS col_int8,
    (i::float4 * 1.5)                                           AS col_float4,
    (i::float8 * 3.14159)                                       AS col_float8,
    (i % 2 = 0)                                                  AS col_bool,
    ('text_' || i::text)                                         AS col_text,
    decode(md5(i::text), 'hex')                                  AS col_bytea,
    (date '2020-01-01' + i)::date                               AS col_date,
    (timestamp '2020-01-01' + (i || ' seconds')::interval)      AS col_ts,
    (timestamptz '2020-01-01 UTC' + (i || ' seconds')::interval) AS col_tstz,
    gen_random_uuid()                                            AS col_uuid,
    jsonb_build_object('n', i)                                   AS col_jsonb,
    (i::numeric * 2.718281828)                                   AS col_numeric
FROM generate_series(1, 500) i;

COPY test_all_types TO '/tmp/pg_vortex_all_types.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_all_types_restored CASCADE;
CREATE TABLE test_all_types_restored (LIKE test_all_types);
COPY test_all_types_restored FROM '/tmp/pg_vortex_all_types.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM test_all_types) <> (SELECT count(*) FROM test_all_types_restored) THEN
        RAISE EXCEPTION 'All-types round-trip row count FAILED';
    ELSE
        RAISE NOTICE 'All-types round-trip row count: PASSED (% rows)', (SELECT count(*) FROM test_all_types);
    END IF;
END $$;

-- Verify integer columns survive exactly.
DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT col_int4, col_int8, col_bool, col_text FROM test_all_types
        EXCEPT
        SELECT col_int4, col_int8, col_bool, col_text FROM test_all_types_restored
        UNION ALL
        SELECT col_int4, col_int8, col_bool, col_text FROM test_all_types_restored
        EXCEPT
        SELECT col_int4, col_int8, col_bool, col_text FROM test_all_types
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'All-types round-trip content FAILED';
    ELSE
        RAISE NOTICE 'All-types round-trip content (int/bool/text): PASSED';
    END IF;
END $$;

\echo 'All round-trip tests completed.'
