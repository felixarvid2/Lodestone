# The DeepSeek agent

An autonomous coding agent works on Lodestone around the clock. It is the DeepSeek model, driven
by the Claude Code CLI inside GitHub Actions. It can run in parallel lanes; only `openscale` runs
now:

| Lane | Provider | Model | Schedule |
|---|---|---|---|
| `openscale` | the openscale API | `deepseek/deepseek-v4.1-flash` | minutes 11 and 41 |
| `runcomputer` (off) | the runcomputer.id API (Anthropic Messages format) | repository variable `RUNCOMPUTER_MODEL` | none |

Each lane has its own chain of runs. `choose.py` gives every backlog task to exactly one lane (a
stable split by the task's marker key), so the two agents never take the same task, and the checks
refuse a change that ticks another lane's task. The repository variable `DEEPSEEK_LANES` (default
`openscale`) lists the lanes that run; with one lane, every task is that lane's.

The `runcomputer` lane is off since 2026-12-17: runcomputer.id withdrew the free
`deepseek-v4.1-flash-1214-free` model, and its other models need a paid balance. To turn it back
on, set `DEEPSEEK_LANES` to `openscale,runcomputer`, set `RUNCOMPUTER_MODEL` (for example
`deepseek-v4.1-flash`) and the `RUNCOMPUTER_API_KEY` secret, and restore its schedule
(`- cron: "26,56 * * * *"`) in the workflow.

## How a run works

`.github/workflows/deepseek-agent.yml` starts at minutes 11 and 41 of every hour, or by hand
(Actions → DeepSeek agent → Run workflow, choosing the lane). Only one agent job per lane runs at
a time. The rest of a run (review, publish, and the CI on the PR, which can wait hours for a runner
when many PRs are queued) overlaps with the next run: each run whose agent produced a change starts
the next run as soon as its agent job is done (the `next` job), and that run takes another task.
The Choose step reads the task of every unfinished run of the lane from its `agent-out` artifact
and `choose.py decide --busy` skips those tasks (and the tasks `(after:)` them); with two changes
already in flight the run is idle. When a publish ends and no other run of the lane is queued or
running, the `restart` job starts one. A run that produced nothing does not chain, and the
schedule takes over. The `next` job also restarts the
other lanes whose chain stopped (`.github/deepseek/revive.sh`): a lane with no run queued or in
progress (run titles name the lane), with a task of its own, and whose last three runs did not all
fail. The `runcomputer` lane gets a 100-minute session and one repair round (60 minutes and two
rounds for `openscale`). A session that runs out of time with work in the tree gets one fresh
25-minute session to finish it (or split the task and finish the part that is done) instead of
losing the work; no finish, repair or conflict session starts after 160 minutes of the job.
When the lane's last run took the same task and did not merge (it ran out of time, conflicted
with main, or failed CI or the review), the next run continues that run's change: the agent job
applies its `agent-out` patch on top of the current main (with conflict markers where main moved,
which the agent must resolve; `.github/deepseek/previous.py` picks the run) instead of starting
over. When its PR failed CI, publish.sh keeps the end of the failed CI log (artifact
`publish-out`) and the next run gets it with the change. A change that still carries conflict
markers fails the checks. Only DeepSeek runs continue a change (an escalated Claude run holds the
Anthropic key and never starts on agent code), only from runs this repository's own schedule or
dispatch started, never after the guard rejected the change, and at most two runs in a row
(`AGENT_RESUMES`). A continued change that no session touched is not published again.

1. **agent** job (read-only repository access):
   - `.github/deepseek/choose.py` decides who runs: DeepSeek by default, or **Claude** (Sonnet 5.5
     through the Anthropic API) when the first open task was closed without merging twice by
     DeepSeek, Claude has not tried it yet, an `ANTHROPIC_API_KEY` secret exists, and fewer than
     `CLAUDE_ESCALATIONS_PER_DAY` (default 3) Claude runs started in the last 24 hours. A Claude run
     gets the task assigned, 50 minutes, 200 turns and one repair round, and its PR is labelled
     `claude`. Agent PRs carry a hidden `<!-- agent-task: … -->` marker that ties them to a task.
   - The agent reads `.github/deepseek/PROMPT.md` and takes the first eligible task in
     `docs/agent/BACKLOG.md`. It implements the task with tests and ticks it off. A split keeps
     the original first line and records the split below it, so the PR keeps its task key.
     The first line is the canonical task identifier. A report that joins the lines of the
     whole original description is also accepted when it matches exactly after normalization.
   - The job then runs fmt, clippy, the tests, cargo-deny and a short fuzz run
     (`.github/deepseek/checks.sh`). The agent gets up to two rounds to fix failures, including
     a missing PR title, description or backlog update. Each invocation must exit successfully
     and return a successful Claude Code result. A turn limit or interrupted repair ends the
     attempt (a first session that runs out of time gets the finishing session above). A failed patch skips model review and cannot merge.
   - If an assigned task leaves no patch, the agent job fails and uploads diagnostics.
     It opens no PR, spends no repair round on an empty diff and waits for the next scheduled
     run. Only closed PRs count toward escalation. This job has no write access.
2. **review** job (read-only): `.github/deepseek/review.py` sends the patch, the PR text and the
   check results to Claude (Sonnet 5.5) as data, with no tools, and gets a structured verdict:
   `approve` or `request_changes` (any blocking issue means `request_changes`). The review is
   **on** unless the repository variable `DEEPSEEK_CLAUDE_REVIEW` is `off` (it was off from
   2026-12-12 to 2026-12-14). While it is off, or without an `ANTHROPIC_API_KEY` secret, the
   verdict is `skipped` and the change merges on the guard and CI alone. The review goes into the
   PR body.
   - **fix** job (read-only, only after `request_changes`): applies the agent's patch to the base
     and runs `guard.sh` on it first. Then Claude Code (`ANTHROPIC_API_KEY`, model
     `CLAUDE_AGENT_MODEL`) fixes the blocking issues, with the review as data in its prompt
     (`.github/deepseek/fix.sh`). Claude gets file tools only (`--restricted --safe-mode
     --strict-mcp-config`: no Bash or other code-running tool, file tools confined to the checkout,
     project settings, hooks, MCP servers and `CLAUDE.md` files ignored), and nothing is built
     before or during that step. The checks then build and run the code in a later step that has
     no key. There is no repair round: if the checks fail, the fix is dropped. This keeps the
     Anthropic key away from agent-written code.
   - **rereview** job (read-only): reviews the fixed patch again with `review.py`. The PR body gets
     both reviews, and the PR the label `claude-fixed`.
   - **Learning from the fix.** The checks step diffs the fixed tree against the agent's own tree
     (recorded before Claude ran), so `claude-fix.diff` holds only Claude's edits. `publish.sh`
     puts it in the PR body as "What Claude changed after the review", within the body size limit.
     Before each run, the agent job builds `claude-fixes.md` from the last 5 `claude-fixed` PRs
     with `.github/deepseek/context.py`: the first review's findings, Claude's notes and its diff,
     and whether the fix merged. The agent is told to read it and not repeat those mistakes.
     `recent-failures.md` shows each failed PR's checks and review, found by heading, not only
     the start of its body.
   - The publish job takes the fixed patch only if its checks passed, and then merges only on the
     second review's `approve`. A second `request_changes` closes the PR; a second review that
     could not run leaves it open with `needs-review`. If the fix fails its checks, the agent's
     own patch is published with the first verdict and closed, as before.
   - Cost: a fix is one Claude Code session (roughly $1–4) plus a second review, for every
     rejected change.
   The scheduled Claude review of merged changes (below) still runs.
3. **publish** job (write access, fresh runner; it never runs the agent's code):
   - `.github/deepseek/guard.sh` rejects any change that:
     - touches a protected path (`.github/`, `deny.toml`, `rust-toolchain.toml`, licences,
       reftest PNGs, the vendored html5lib data, and at any depth `CLAUDE.md`, `AGENTS.md`,
       `.claude/`, `.mcp.json` and `.cargo/`);
     - removes tests or adds `#[ignore]`;
     - lowers the html5lib or WPT CSS `BASELINE`, drops a previously passing case from
       `tests/wpt/expected-pass.txt` or changes the vendored WPT cases, fonts, manifest or revision;
     - removes `unsafe_code = "forbid"`;
     - adds `todo!()`/`unimplemented!()`;
     - adds binary files;
     - changes more than 4000 lines.
   - The publisher checks the staged backlog against the base again. The PR marker comes from
     the completed task even if `TASK.txt` is missing. For an unfinished attempt without a
     completed task it uses the assignment, so a failed PR still counts for escalation.
   - It merges the current `main` into the branch first (main moves while the agent runs), then
     pushes `deepseek/run-<id>` and opens a PR labelled `deepseek`.
   - It starts the full CI (`ci.yml`) on the branch. It merges the PR into `main` (merge commit)
     only if CI is green **and** the review said `approve` (or `skipped`); for a fixed change, the
     second review must say `approve`. Before merging it takes
     in what reached `main` during CI and runs CI again (at most twice more). If `main` cannot be
     merged cleanly, the PR is closed with the label `conflict`; that does not count towards
     escalation, and the next run continues the change on top of the new `main`. A failed CI or
     `request_changes` closes the PR with the reason. If the review could not run (API error,
     refusal), the PR stays open with the label `needs-review` for a person.
     Closed PRs are shown to the agent in the next run, so it does not repeat a failed approach,
     and two closed PRs for the same task escalate it to Claude.

Claude reviews the merged DeepSeek changes twice a day (a scheduled Claude Code task) and opens
fix PRs where needed.

Run `python3 -m unittest discover -s .github/deepseek` on Linux with Git, Bash, jq and GNU
coreutils to check the workflow offline. The integration tests use a temporary Git repository,
a local remote and stand-ins for the model and GitHub CLIs.

## Setup (repository owner, once)

1. Settings → Secrets and variables → Actions → New repository secret: `OPENSCALE_API_KEY` with the
   openscale key. The `runcomputer` lane's free model needs no key; a `RUNCOMPUTER_API_KEY` secret
   is used when present (needed for its paid models).
2. Settings → Actions → General → Workflow permissions: "Read and write permissions", and tick
   "Allow GitHub Actions to create and approve pull requests".
3. Optional, for the Claude review and escalation: a repository secret `ANTHROPIC_API_KEY` (a key
   from the Claude Console). Set a spend limit for its workspace in the Console. Repository
   variables (optional): `CLAUDE_ESCALATIONS_PER_DAY` (default 3; 0 turns escalation off),
   `CLAUDE_AGENT_MODEL` and `CLAUDE_REVIEW_MODEL` (default `claude-sonnet-5-5`). Rough cost: a
   review is a few cents to about $0.30; an escalated run a few dollars.

## Progress page

Live progress: <https://felixarvid2.github.io/Lodestone/>

The page shows backlog progress (overall and per section), the next five tasks the agent will pick,
completed tasks with their "Done:" notes, the roadmap phases, test results from a real
`cargo test --workspace` run (totals, per crate, html5lib conformance; failures in red), the last 10
agent runs, merged and open PRs, and lines of Rust per crate.

Right below the overall progress it shows a "Browser features" table, generated from
`docs/features.toml` (categories of features, each `supported`, `partial`, `planned` or
`unsupported`, with a note and an optional `demo` name). **Agents must keep `docs/features.toml`
up to date**: whoever implements, extends or removes a feature updates its entry in the same
change, in step with `docs/ENGINE_ROADMAP.md`. A malformed file shows "Feature list unavailable"
instead of breaking the build.

At the bottom, "Rendered by Lodestone" is a gallery of the pages in `.github/pages/demo/`
(self-contained HTML, no scripts or images, using only implemented features). The workflow renders
each one with `lode-shell --png` into `_site/demo/<name>.png` before `build.py` runs (a failed
render shows "render failed" and does not block deployment). When you add a feature, consider
adding or extending a demo and pointing the feature's `demo` key at it.

`.github/workflows/pages.yml` rebuilds it on every push to `main`, after every DeepSeek agent run
(`workflow_run`, because the agent's merges use `GITHUB_TOKEN` and do not trigger `push`
workflows), hourly, and by hand. `.github/pages/build.py` builds it; test it with
`python3 -m unittest discover -s .github/pages -p 'test_*.py'`.

One-time setup (repository owner): Settings → Pages → Build and deployment → Source: GitHub Actions.

## Pause or stop

Every run starts with the `gate` job, which stops the run when the agent is paused.

- Pause with the pause file (the default, and the way Claude sessions pause it): merge an empty
  `docs/agent/PAUSED` into `main`. `gate`, and the agent job after it has waited for the lane's
  previous one, read it from the latest `main` through the API, so runs that are already queued
  or waiting stop too, and the `next` job does not chain a new run. Remove the file
  from `main` to resume. The agent cannot lift the pause: `guard.sh` rejects any change to the
  file.
- Pause without a commit: Settings → Secrets and variables → Actions → Variables →
  `DEEPSEEK_AGENT_PAUSED` = `true`. Delete the variable or set it to anything else to resume.
- Stop for good: Actions → DeepSeek agent → "…" → Disable workflow.

A run that is already past `gate` finishes, and can still open and merge its PR; cancel it under
Actions if it must not. Both pauses are independent: the agent runs only when neither is set.

## Steering

### Claude sessions working alongside the agent

Claude sessions merge into the same `main`, so their changes can make an agent PR conflict.
To keep that rare:

- Claim a task (`(claimed: claude)`) on `main` before starting it, so a run that starts later skips
  it. A run already in progress may still pick it; close its PR as a duplicate if yours lands first.
- In the shared docs (`docs/agent/BACKLOG.md`, `docs/ENGINE_ROADMAP.md`, `docs/features.toml`, the
  test-count lines in `README.md` and `docs/ENGINE_TESTING.md`), change only the lines your task
  needs: no reflowing or reordering of other entries, and new backlog tasks go at the end.
- While a DeepSeek run is in progress or a `deepseek` PR is open, merge at most one PR that
  touches those files, and update test counts in that same PR rather than in separate commits.
- Only Claude sessions update the test-count lines. The DeepSeek agent leaves them alone (see
  `.github/deepseek/PROMPT.md`), so the counts can lag behind its merges until the next Claude PR.
- If an approved agent PR conflicts anyway, resolve it (merge `main` into its branch, keep both
  sides' doc lines, re-run the checks) instead of leaving it open.

### Backlog

Edit `docs/agent/BACKLOG.md`: reorder, add or remove tasks. The agent works from the top. A task
marked `(claimed: claude)` is reserved for a Claude session; the agent (and the escalation logic)
skips it. Remove the mark to hand the task back. Logs of
every run (the full agent transcript, the check report and the patch) are in the run's `agent-out`
artifact for 14 days.
