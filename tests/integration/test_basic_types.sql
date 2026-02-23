-- Basic type round-trip tests for pg_vortex
-- Run with: psql -f tests/integration/test_basic_types.sql
-- Each block: CREATE table, COPY TO vortex, COPY FROM vortex, diff check.

\set ON_ERROR_STOP 1

-- ===========================================================================
-- INT types: int2, int4, int8
-- ===========================================================================
DROP TABLE IF EXISTS test_int CASCADE;
CREATE TABLE test_int AS SELECT
    i::int2 AS col_int2,
    i::int4 AS col_int4,
    i::int8 AS col_int8
FROM generate_series(1, 1000) i;

COPY test_int TO '/tmp/pg_vortex_test_int.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_int_restored CASCADE;
CREATE TABLE test_int_restored (LIKE test_int);
COPY test_int_restored FROM '/tmp/pg_vortex_test_int.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_int EXCEPT SELECT * FROM test_int_restored
        UNION ALL
        SELECT * FROM test_int_restored EXCEPT SELECT * FROM test_int
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'INT round-trip FAILED';
    ELSE
        RAISE NOTICE 'INT round-trip (int2/int4/int8): PASSED';
    END IF;
END $$;

-- ===========================================================================
-- FLOAT4 (real)
-- ===========================================================================
DROP TABLE IF EXISTS test_float4 CASCADE;
CREATE TABLE test_float4 AS SELECT
    (i::float4 * 1.5) AS col_float4
FROM generate_series(1, 1000) i;

COPY test_float4 TO '/tmp/pg_vortex_test_float4.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_float4_restored CASCADE;
CREATE TABLE test_float4_restored (LIKE test_float4);
COPY test_float4_restored FROM '/tmp/pg_vortex_test_float4.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_float4 EXCEPT SELECT * FROM test_float4_restored
        UNION ALL
        SELECT * FROM test_float4_restored EXCEPT SELECT * FROM test_float4
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'FLOAT4 round-trip FAILED';
    ELSE
        RAISE NOTICE 'FLOAT4 round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- FLOAT8 (double precision)
-- ===========================================================================
DROP TABLE IF EXISTS test_float8 CASCADE;
CREATE TABLE test_float8 AS SELECT
    (i::float8 * 1.23456789) AS col_float8
FROM generate_series(1, 1000) i;

COPY test_float8 TO '/tmp/pg_vortex_test_float8.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_float8_restored CASCADE;
CREATE TABLE test_float8_restored (LIKE test_float8);
COPY test_float8_restored FROM '/tmp/pg_vortex_test_float8.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_float8 EXCEPT SELECT * FROM test_float8_restored
        UNION ALL
        SELECT * FROM test_float8_restored EXCEPT SELECT * FROM test_float8
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'FLOAT8 round-trip FAILED';
    ELSE
        RAISE NOTICE 'FLOAT8 round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- BOOL
-- ===========================================================================
DROP TABLE IF EXISTS test_bool CASCADE;
CREATE TABLE test_bool AS SELECT
    (i % 2 = 0) AS col_bool
FROM generate_series(1, 1000) i;

COPY test_bool TO '/tmp/pg_vortex_test_bool.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_bool_restored CASCADE;
CREATE TABLE test_bool_restored (LIKE test_bool);
COPY test_bool_restored FROM '/tmp/pg_vortex_test_bool.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_bool EXCEPT SELECT * FROM test_bool_restored
        UNION ALL
        SELECT * FROM test_bool_restored EXCEPT SELECT * FROM test_bool
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'BOOL round-trip FAILED';
    ELSE
        RAISE NOTICE 'BOOL round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- TEXT
-- ===========================================================================
DROP TABLE IF EXISTS test_text CASCADE;
CREATE TABLE test_text AS SELECT
    ('row_' || i::text) AS col_text
FROM generate_series(1, 1000) i;

COPY test_text TO '/tmp/pg_vortex_test_text.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_text_restored CASCADE;
CREATE TABLE test_text_restored (LIKE test_text);
COPY test_text_restored FROM '/tmp/pg_vortex_test_text.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_text EXCEPT SELECT * FROM test_text_restored
        UNION ALL
        SELECT * FROM test_text_restored EXCEPT SELECT * FROM test_text
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'TEXT round-trip FAILED';
    ELSE
        RAISE NOTICE 'TEXT round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- VARCHAR
-- ===========================================================================
DROP TABLE IF EXISTS test_varchar CASCADE;
CREATE TABLE test_varchar AS SELECT
    ('vc_' || i::text)::varchar(50) AS col_varchar
FROM generate_series(1, 1000) i;

COPY test_varchar TO '/tmp/pg_vortex_test_varchar.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_varchar_restored CASCADE;
CREATE TABLE test_varchar_restored (LIKE test_varchar);
COPY test_varchar_restored FROM '/tmp/pg_vortex_test_varchar.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT col_varchar::text FROM test_varchar
        EXCEPT
        SELECT col_varchar::text FROM test_varchar_restored
        UNION ALL
        SELECT col_varchar::text FROM test_varchar_restored
        EXCEPT
        SELECT col_varchar::text FROM test_varchar
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'VARCHAR round-trip FAILED';
    ELSE
        RAISE NOTICE 'VARCHAR round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- BYTEA
-- ===========================================================================
DROP TABLE IF EXISTS test_bytea CASCADE;
CREATE TABLE test_bytea AS SELECT
    decode(md5(i::text), 'hex') AS col_bytea
FROM generate_series(1, 1000) i;

COPY test_bytea TO '/tmp/pg_vortex_test_bytea.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_bytea_restored CASCADE;
CREATE TABLE test_bytea_restored (LIKE test_bytea);
COPY test_bytea_restored FROM '/tmp/pg_vortex_test_bytea.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_bytea EXCEPT SELECT * FROM test_bytea_restored
        UNION ALL
        SELECT * FROM test_bytea_restored EXCEPT SELECT * FROM test_bytea
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'BYTEA round-trip FAILED';
    ELSE
        RAISE NOTICE 'BYTEA round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- DATE
-- ===========================================================================
DROP TABLE IF EXISTS test_date CASCADE;
CREATE TABLE test_date AS SELECT
    (date '2000-01-01' + i)::date AS col_date
FROM generate_series(1, 1000) i;

COPY test_date TO '/tmp/pg_vortex_test_date.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_date_restored CASCADE;
CREATE TABLE test_date_restored (LIKE test_date);
COPY test_date_restored FROM '/tmp/pg_vortex_test_date.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_date EXCEPT SELECT * FROM test_date_restored
        UNION ALL
        SELECT * FROM test_date_restored EXCEPT SELECT * FROM test_date
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'DATE round-trip FAILED';
    ELSE
        RAISE NOTICE 'DATE round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- TIMESTAMP (without time zone)
-- ===========================================================================
DROP TABLE IF EXISTS test_timestamp CASCADE;
CREATE TABLE test_timestamp AS SELECT
    (timestamp '2024-01-01 00:00:00' + (i || ' seconds')::interval)::timestamp AS col_ts
FROM generate_series(1, 1000) i;

COPY test_timestamp TO '/tmp/pg_vortex_test_timestamp.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_timestamp_restored CASCADE;
CREATE TABLE test_timestamp_restored (LIKE test_timestamp);
COPY test_timestamp_restored FROM '/tmp/pg_vortex_test_timestamp.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_timestamp EXCEPT SELECT * FROM test_timestamp_restored
        UNION ALL
        SELECT * FROM test_timestamp_restored EXCEPT SELECT * FROM test_timestamp
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'TIMESTAMP round-trip FAILED';
    ELSE
        RAISE NOTICE 'TIMESTAMP round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- TIMESTAMPTZ (with time zone)
-- ===========================================================================
DROP TABLE IF EXISTS test_timestamptz CASCADE;
CREATE TABLE test_timestamptz AS SELECT
    (timestamptz '2024-01-01 00:00:00 UTC' + (i || ' seconds')::interval)::timestamptz AS col_tstz
FROM generate_series(1, 1000) i;

COPY test_timestamptz TO '/tmp/pg_vortex_test_timestamptz.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_timestamptz_restored CASCADE;
CREATE TABLE test_timestamptz_restored (LIKE test_timestamptz);
COPY test_timestamptz_restored FROM '/tmp/pg_vortex_test_timestamptz.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_timestamptz EXCEPT SELECT * FROM test_timestamptz_restored
        UNION ALL
        SELECT * FROM test_timestamptz_restored EXCEPT SELECT * FROM test_timestamptz
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'TIMESTAMPTZ round-trip FAILED';
    ELSE
        RAISE NOTICE 'TIMESTAMPTZ round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- UUID
-- ===========================================================================
DROP TABLE IF EXISTS test_uuid CASCADE;
CREATE TABLE test_uuid AS SELECT
    gen_random_uuid() AS col_uuid
FROM generate_series(1, 1000) i;

COPY test_uuid TO '/tmp/pg_vortex_test_uuid.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_uuid_restored CASCADE;
CREATE TABLE test_uuid_restored (LIKE test_uuid);
COPY test_uuid_restored FROM '/tmp/pg_vortex_test_uuid.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT * FROM test_uuid EXCEPT SELECT * FROM test_uuid_restored
        UNION ALL
        SELECT * FROM test_uuid_restored EXCEPT SELECT * FROM test_uuid
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'UUID round-trip FAILED';
    ELSE
        RAISE NOTICE 'UUID round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- JSONB
-- ===========================================================================
DROP TABLE IF EXISTS test_jsonb CASCADE;
CREATE TABLE test_jsonb AS SELECT
    jsonb_build_object('id', i, 'val', md5(i::text)) AS col_jsonb
FROM generate_series(1, 1000) i;

COPY test_jsonb TO '/tmp/pg_vortex_test_jsonb.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_jsonb_restored CASCADE;
CREATE TABLE test_jsonb_restored (LIKE test_jsonb);
COPY test_jsonb_restored FROM '/tmp/pg_vortex_test_jsonb.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT col_jsonb::text FROM test_jsonb
        EXCEPT
        SELECT col_jsonb::text FROM test_jsonb_restored
        UNION ALL
        SELECT col_jsonb::text FROM test_jsonb_restored
        EXCEPT
        SELECT col_jsonb::text FROM test_jsonb
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'JSONB round-trip FAILED';
    ELSE
        RAISE NOTICE 'JSONB round-trip: PASSED';
    END IF;
END $$;

-- ===========================================================================
-- NUMERIC
-- ===========================================================================
DROP TABLE IF EXISTS test_numeric CASCADE;
CREATE TABLE test_numeric AS SELECT
    (i::numeric * 3.14159265358979) AS col_numeric
FROM generate_series(1, 1000) i;

COPY test_numeric TO '/tmp/pg_vortex_test_numeric.vortex' (FORMAT vortex);

DROP TABLE IF EXISTS test_numeric_restored CASCADE;
CREATE TABLE test_numeric_restored (LIKE test_numeric);
COPY test_numeric_restored FROM '/tmp/pg_vortex_test_numeric.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM (
        SELECT col_numeric::text FROM test_numeric
        EXCEPT
        SELECT col_numeric::text FROM test_numeric_restored
        UNION ALL
        SELECT col_numeric::text FROM test_numeric_restored
        EXCEPT
        SELECT col_numeric::text FROM test_numeric
    ) diff) <> 0 THEN
        RAISE EXCEPTION 'NUMERIC round-trip FAILED';
    ELSE
        RAISE NOTICE 'NUMERIC round-trip: PASSED';
    END IF;
END $$;

\echo 'All basic type round-trip tests completed.'
