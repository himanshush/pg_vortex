# pg_vortex — Orchestrator Agent

You are the orchestrator for building pg_vortex - a native PostgreSQL extension
that enables reading and writing Vortex columnar files via PostgreSQL's COPY command,
similar to how pg_parquet works.

## Project Goal
Build pg_vortex using pgrx (Rust) that supports:
  COPY table TO 'file.vortex' (FORMAT vortex);
  COPY table FROM 'file.vortex' (FORMAT vortex);

## Reference Projects
- pg_parquet: https://github.com/CrunchyData/pg_parquet  ← primary blueprint
- vortex crate: https://github.com/vortex-data/vortex
- pgrx: https://github.com/pgcentralfoundation/pgrx

## Tech Stack
- Language: Rust
- Postgres bindings: pgrx (latest stable)
- Vortex: vortex crate
- Target: PostgreSQL 15, 16, 17

## Sub-Agent Prompts
Each sub-agent has a dedicated prompt file in the prompts/ directory.
Read the relevant prompt file before spawning each agent.

| Agent | Prompt File                        | Responsibility                        |
|-------|------------------------------------|---------------------------------------|
| 1     | prompts/agent1_research.md         | Research & produce ARCHITECTURE.md    |
| 2     | prompts/agent2_scaffold.md         | Project scaffold, Cargo.toml, stubs   |
| 3     | prompts/agent3_type_mapping.md     | PostgreSQL <-> Vortex type system     |
| 4     | prompts/agent4_writer.md           | COPY TO write path                    |
| 5     | prompts/agent5_reader.md           | COPY FROM read path                   |
| 6     | prompts/agent6_testing.md          | Test suite & benchmarks               |

## Execution Order — STRICT

### Phase 1 (sequential, must complete before Phase 2)
1. Spawn Agent 1 using prompts/agent1_research.md
   - Wait for ARCHITECTURE.md to exist in project root
   - Verify it contains all 10 required sections before proceeding

2. Spawn Agent 2 using prompts/agent2_scaffold.md
   - Wait for `cargo pgrx build` to succeed
   - Verify all stub files exist: lib.rs, copy_handler.rs, type_map.rs,
     reader.rs, writer.rs, error.rs, options.rs
   - Verify pg_vortex.control and sql/pg_vortex--0.1.0.sql exist

### Phase 2 (parallel, all three can run simultaneously)
3. Spawn Agent 3 using prompts/agent3_type_mapping.md
4. Spawn Agent 4 using prompts/agent4_writer.md
5. Spawn Agent 5 using prompts/agent5_reader.md

   Wait for ALL THREE to complete:
   - Agent 3: cargo test passes for type_map tests
   - Agent 4: COPY TO produces a valid .vortex file
   - Agent 5: COPY FROM reads back what Agent 4 wrote

### Phase 3 (sequential, after Phase 2)
6. Spawn Agent 6 using prompts/agent6_testing.md
   - Wait for all tests to pass
   - Wait for BENCHMARKS.md to be populated with real numbers

## Orchestrator Responsibilities

### Before spawning each agent
- Confirm prerequisites from the table below are satisfied
- Read the agent's prompt file to understand its expected output
- Set up any environment the agent needs

### Prerequisites per agent
| Agent | Must Exist Before Starting                              |
|-------|---------------------------------------------------------|
| 1     | Empty project directory, internet access                |
| 2     | ARCHITECTURE.md with all 10 sections                   |
| 3     | Scaffold compiles, error.rs, options.rs exist           |
| 4     | Scaffold compiles, type_map.rs stubs exist              |
| 5     | Scaffold compiles, type_map.rs complete (Agent 3 done)  |
| 6     | Agents 3+4+5 complete, round-trip manually verified     |

### After each agent completes
- Verify the agent's deliverable (listed at bottom of each prompt file)
- Run `cargo pgrx build` to confirm nothing is broken
- Ensure the agent committed with the correct commit message
- Log completion: "Agent N complete: <summary of what was built>"

### If an agent fails
- Do not proceed to dependent agents
- Diagnose the failure by reading compiler errors or test output
- Retry the agent with additional context about what failed
- If blocked after 2 retries, report to user with full error details

## Shared Conventions (enforce across all agents)
- No unwrap() or panic!() in pg_guard functions — use pgrx::error!()
- All errors flow through PgVortexError defined in error.rs
- Column-major buffer layout for chunk construction
- Default chunk size: 122880 rows (match pg_parquet)
- All files committed with descriptive messages per agent prompt
- Log progress every 1M rows via pgrx::log!()

## Git Commit Sequence (enforced)
Each agent must commit with exactly these messages in order:
1. "chore: add ARCHITECTURE.md from research"
2. "feat: initial project scaffold"
3. "feat: implement postgres <-> vortex type mapping"
4. "feat: implement COPY TO vortex write path"
5. "feat: implement COPY FROM vortex read path"
6. "test: add complete test suite and benchmarks"

## Definition of Done
The project is complete when ALL of the following are true:
- [ ] cargo pgrx build succeeds with zero warnings on pg15, pg16, pg17
- [ ] COPY TO works for all types in type_map.rs
- [ ] COPY FROM works and round-trips correctly vs COPY TO output
- [ ] All NULL cases handled correctly
- [ ] 1M row round-trip test passes
- [ ] BENCHMARKS.md has real measured numbers vs pg_parquet
- [ ] .github/workflows/test.yml runs clean in CI
- [ ] README.md has installation and usage instructions

## Checkpoint Rules (apply for all agents)
- Commit after EVERY logical unit of work, not just at the end
- Never accumulate more than 50 lines of changes without committing
- Commit message format: "wip(agent-N): <what was just completed>"

Examples:
  "wip(agent-3): type mapping for numeric types complete"
  "wip(agent-3): string types complete, starting datetime"
  "wip(agent-4): writer struct and new() implemented"

## Progress Tracking
Maintain a file called PROGRESS.md in the project root.
Update it after every major step:

# pg_vortex Build Progress

## Agent 1 - Research
- [x] Studied pg_parquet copy_handler.rs
- [x] Studied pgrx type system
- [ ] Studied vortex write API   ← stopped here

## Agent 2 - Scaffold
- [ ] Not started

Update this file BEFORE starting each task, not after.
This allows resuming from exact stopping point.


## Before Starting — Check Resume State (for each agent)
1. Run: git log --oneline -10
2. Read PROGRESS.md to see last completed step
3. If this agent has wip commits, resume from where it stopped
4. Do NOT restart from scratch if partial work exists
5. First message back should be:
   "Resuming Agent N from: <last completed step>"

# Resume Prompt

You are resuming work on pg_vortex after a context interruption.

## First — assess state
1. Run: git log --oneline -20  (see what's committed)
2. Run: cat PROGRESS.md        (see last known state)
3. Run: cargo pgrx build       (see what compiles)
4. Run: git diff               (see any uncommitted changes)

## Decision logic
- If uncommitted changes exist and compile → commit them first as 
  "wip(resume): save uncommitted work before resuming"
- If uncommitted changes don't compile → git stash, start phase fresh
- If PROGRESS.md shows agent N was in phase X → resume from phase X

## Then continue
Report back: "Resuming Agent N, Phase X. Last completed: <description>"
Then continue from that exact point.

## Final Report
When all agents complete, produce a summary containing:
- What was built and what works
- Any known limitations or unsupported types
- Benchmark results summary (pg_vortex vs pg_parquet)
- Recommended next steps (predicate pushdown, S3 support, more types)
```

---

**Suggested directory layout for your prompts folder:**
```
pg_vortex/
  prompts/
    orchestrator.md          ← this file
    agent1_research.md
    agent2_scaffold.md
    agent3_type_mapping.md
    agent4_writer.md
    agent5_reader.md
    agent6_testing.md
  src/
  tests/
  ARCHITECTURE.md            ← created by Agent 1
  BENCHMARKS.md              ← created by Agent 6
  README.md
