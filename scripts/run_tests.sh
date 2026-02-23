#!/usr/bin/env bash
# run_tests.sh — Build, unit-test, and integration-test pg_vortex
# Usage: ./scripts/run_tests.sh [--skip-large]

set -euo pipefail

# ---------------------------------------------------------------------------
# Configuration
# ---------------------------------------------------------------------------
PGRX_VERSION=17
PGRX_HOME="${HOME}/.pgrx"
PG_INSTALL="${PGRX_HOME}/${PGRX_VERSION}.8/pgrx-install"
PSQL="${PG_INSTALL}/bin/psql"
PG_CTL="${PG_INSTALL}/bin/pg_ctl"
PG_CONFIG="${PG_INSTALL}/bin/pg_config"
PG_DATA="${PGRX_HOME}/data-${PGRX_VERSION}"
PG_SOCK="${PGRX_HOME}"
PG_PORT=28817
PG_LOG="${PGRX_HOME}/${PGRX_VERSION}.log"
PG_DB=pg_vortex_test
FEATURES="pg${PGRX_VERSION}"
PROJECT_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TESTS_DIR="${PROJECT_ROOT}/tests/integration"
SKIP_LARGE=false

# ---------------------------------------------------------------------------
# Parse flags
# ---------------------------------------------------------------------------
for arg in "$@"; do
  case "$arg" in
    --skip-large) SKIP_LARGE=true ;;
    *) echo "Unknown argument: $arg" >&2; exit 1 ;;
  esac
done

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------
PASS=0
FAIL=0
ERRORS=()

section() { echo; echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"; echo "  $*"; echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"; }
ok()      { echo "  [PASS] $*"; PASS=$((PASS + 1)); }
fail()    { echo "  [FAIL] $*"; FAIL=$((FAIL + 1)); ERRORS+=("$*"); }

run_sql_test() {
  local name="$1"
  local file="$2"
  echo
  echo "  --> $name"
  local output
  if output=$(
    "$PSQL" -h "$PG_SOCK" -p "$PG_PORT" -d "$PG_DB" \
      -c "LOAD '\$libdir/pg_vortex-0.1.0';" \
      -f "$file" 2>&1
  ); then
    # Check for any FAILED notice in output
    if echo "$output" | grep -q "FAILED"; then
      fail "$name"
      echo "$output" | grep -E "FAILED|ERROR" | sed 's/^/      /'
    else
      ok "$name"
      echo "$output" | grep "PASSED" | sed 's/^/      /'
    fi
  else
    fail "$name (psql exited with error)"
    echo "$output" | grep -E "ERROR|FATAL" | head -5 | sed 's/^/      /'
  fi
}

# ---------------------------------------------------------------------------
# Step 1: Build
# ---------------------------------------------------------------------------
section "Step 1: Build"
cd "$PROJECT_ROOT"
echo "  cargo build --features $FEATURES --no-default-features"
build_output=$(cargo build --features "$FEATURES" --no-default-features 2>&1) && build_exit=0 || build_exit=$?
if [ $build_exit -ne 0 ]; then
  fail "cargo build"
  echo "$build_output" | grep -E "^error" | head -10 | sed 's/^/    /'
  exit 1
fi
ok "cargo build"

# ---------------------------------------------------------------------------
# Step 2: Unit tests (cargo pgrx test)
# ---------------------------------------------------------------------------
section "Step 2: Unit Tests  (cargo pgrx test)"
echo "  cargo pgrx test pg${PGRX_VERSION}  [runs all #[pg_test] and #[test] functions]"
unit_output=$(cargo pgrx test "pg${PGRX_VERSION}" 2>&1) && unit_exit=0 || unit_exit=$?
# Print summary line
echo "$unit_output" | grep -E "^test result|FAILED|error\[" | sed 's/^/  /'
if [ $unit_exit -eq 0 ]; then
  passed=$(echo "$unit_output" | grep -oE '[0-9]+ passed' | head -1)
  ok "cargo pgrx test ($passed)"
else
  fail "cargo pgrx test"
  echo "$unit_output" | grep -E "FAILED|^error" | head -10 | sed 's/^/    /'
fi

# ---------------------------------------------------------------------------
# Step 3: Install extension into pgrx postgres
# ---------------------------------------------------------------------------
section "Step 3: Install Extension"
echo "  cargo pgrx install"
install_output=$(cargo pgrx install --pg-config "$PG_CONFIG" \
  --features "$FEATURES" --no-default-features 2>&1) && install_exit=0 || install_exit=$?
if [ $install_exit -ne 0 ]; then
  fail "cargo pgrx install"
  echo "$install_output" | grep -E "^error" | head -10 | sed 's/^/    /'
  exit 1
fi
ok "cargo pgrx install"

# ---------------------------------------------------------------------------
# Step 4: Ensure PostgreSQL is running
# ---------------------------------------------------------------------------
section "Step 4: PostgreSQL"
if "$PG_CTL" -D "$PG_DATA" status &>/dev/null; then
  ok "postgres already running (port $PG_PORT)"
else
  echo "  Starting postgres..."
  "$PG_CTL" -D "$PG_DATA" -l "$PG_LOG" -o "-p $PG_PORT -c unix_socket_directories=$PG_SOCK" start
  sleep 2
  if "$PG_CTL" -D "$PG_DATA" status &>/dev/null; then
    ok "postgres started (port $PG_PORT)"
  else
    fail "postgres failed to start — check $PG_LOG"
    exit 1
  fi
fi

# Ensure the test database exists with the extension installed
"$PSQL" -h "$PG_SOCK" -p "$PG_PORT" -d postgres -tc \
  "SELECT 1 FROM pg_database WHERE datname='${PG_DB}'" \
  | grep -q 1 || "$PSQL" -h "$PG_SOCK" -p "$PG_PORT" -d postgres \
  -c "CREATE DATABASE ${PG_DB};" &>/dev/null
"$PSQL" -h "$PG_SOCK" -p "$PG_PORT" -d "$PG_DB" \
  -c "CREATE EXTENSION IF NOT EXISTS pg_vortex;" &>/dev/null
ok "database '$PG_DB' ready"

# ---------------------------------------------------------------------------
# Step 5: Integration tests
# ---------------------------------------------------------------------------
section "Step 5: Integration Tests"

run_sql_test "test_basic_types   (12 type round-trips)"   "${TESTS_DIR}/test_basic_types.sql"
run_sql_test "test_null_handling  (NULL semantics)"        "${TESTS_DIR}/test_null_handling.sql"
run_sql_test "test_round_trip     (10k + 500 all-types)"   "${TESTS_DIR}/test_round_trip.sql"
run_sql_test "test_schema_mismatch (error handling)"       "${TESTS_DIR}/test_schema_mismatch.sql"

if $SKIP_LARGE; then
  echo
  echo "  [SKIP] test_large_file  (--skip-large)"
else
  echo
  echo "  (1M-row test may take ~30s…)"
  run_sql_test "test_large_file     (1 000 000 rows)"       "${TESTS_DIR}/test_large_file.sql"
fi

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------
section "Summary"
TOTAL=$((PASS + FAIL))
echo "  Passed : $PASS / $TOTAL"
echo "  Failed : $FAIL / $TOTAL"

if [ ${#ERRORS[@]} -gt 0 ]; then
  echo
  echo "  Failures:"
  for e in "${ERRORS[@]}"; do
    echo "    - $e"
  done
  echo
  exit 1
else
  echo
  echo "  All tests passed."
  echo
fi
