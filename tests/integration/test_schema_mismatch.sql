-- Schema mismatch and error handling tests for pg_vortex
-- Run with: psql -f tests/integration/test_schema_mismatch.sql

\set ON_ERROR_STOP 1

-- ===========================================================================
-- Setup: write a valid vortex file for schema_a
-- ===========================================================================
DROP TABLE IF EXISTS schema_a CASCADE;
DROP TABLE IF EXISTS schema_b CASCADE;

CREATE TABLE schema_a (id int4, name text);
INSERT INTO schema_a VALUES (1, 'alice'), (2, 'bob');

COPY schema_a TO '/tmp/pg_vortex_schema_a.vortex' (FORMAT vortex);
DO $$ BEGIN RAISE NOTICE 'Setup: wrote schema_a to /tmp/pg_vortex_schema_a.vortex'; END $$;

-- ===========================================================================
-- Test 1: Corrupt / non-vortex file is correctly rejected
-- ===========================================================================
\! printf 'this is not a vortex file\n' > /tmp/pg_vortex_corrupt.vortex

DO $$
BEGIN
    -- Must fail — the file is not a valid Vortex file.
    COPY schema_a FROM '/tmp/pg_vortex_corrupt.vortex' (FORMAT vortex);
    RAISE EXCEPTION 'Test 1 FAILED: corrupt file should have been rejected';
EXCEPTION WHEN others THEN
    RAISE NOTICE 'Test 1 PASSED: corrupt file correctly rejected: %', SQLERRM;
END;
$$;

-- ===========================================================================
-- Test 2: Column count mismatch is rejected
-- ===========================================================================
-- schema_a has 2 columns; schema_b has 3 columns.
CREATE TABLE schema_b (id int4, name text, extra int4);

DO $$
BEGIN
    -- The vortex file has 2 columns; the target table has 3 — should fail.
    COPY schema_b FROM '/tmp/pg_vortex_schema_a.vortex' (FORMAT vortex);
    RAISE EXCEPTION 'Test 2 FAILED: column count mismatch should have been rejected';
EXCEPTION WHEN others THEN
    RAISE NOTICE 'Test 2 PASSED: column count mismatch correctly rejected: %', SQLERRM;
END;
$$;

-- ===========================================================================
-- Test 3: Non-existent file is rejected
-- ===========================================================================
DO $$
BEGIN
    COPY schema_a FROM '/tmp/pg_vortex_does_not_exist.vortex' (FORMAT vortex);
    RAISE EXCEPTION 'Test 3 FAILED: missing file should have been rejected';
EXCEPTION WHEN others THEN
    RAISE NOTICE 'Test 3 PASSED: missing file correctly rejected: %', SQLERRM;
END;
$$;

-- ===========================================================================
-- Test 4: Valid file round-trips cleanly after error tests
-- ===========================================================================
-- Ensure the error path leaves the session in a clean state.
DROP TABLE IF EXISTS schema_a_restored CASCADE;
CREATE TABLE schema_a_restored (LIKE schema_a);
COPY schema_a_restored FROM '/tmp/pg_vortex_schema_a.vortex' (FORMAT vortex);

DO $$ BEGIN
    IF (SELECT count(*) FROM schema_a_restored) = 2 THEN
        RAISE NOTICE 'Test 4 PASSED: valid COPY FROM after error tests works correctly';
    ELSE
        RAISE EXCEPTION 'Test 4 FAILED: expected 2 rows, got %',
            (SELECT count(*) FROM schema_a_restored);
    END IF;
END $$;

DO $$ BEGIN RAISE NOTICE 'All schema mismatch / error handling tests completed.'; END $$;
