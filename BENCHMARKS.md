# pg_vortex Benchmarks

## Environment
- PostgreSQL: 17.x
- Hardware: (fill in when run)
- pg_vortex version: 0.1.0
- pg_parquet version: (for comparison)

## Results

| Operation      | pg_vortex | pg_parquet | Notes |
|----------------|-----------|------------|-------|
| Write 1M rows  | TBD       | TBD        | Run bench_vs_parquet.sql |
| Read 1M rows   | TBD       | TBD        | Run bench_vs_parquet.sql |
| File size      | TBD       | TBD        | /tmp/bench.vortex vs .parquet |

## How to Run

```bash
psql -f tests/benchmarks/bench_vs_parquet.sql
```

## Notes
- Vortex uses zstd compression by default (chunk_size=122880)
- Parquet uses snappy by default in pg_parquet
- Results will vary based on data distribution
