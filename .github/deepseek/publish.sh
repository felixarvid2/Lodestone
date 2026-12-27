#!/usr/bin/env bash
# Applies the agent's patch to a fresh checkout, guards it, pushes a branch, opens a PR, runs the
# full CI on it and merges it into main when CI is green and the Claude review approved it. No
# agent-written code is executed here.
#
# Expects: GH_TOKEN, BASE_SHA, AGENT_OUT (downloaded artifact), GUARD and CHOOSE (copies of
# guard.sh and choose.py taken before the patch was applied), RUN_URL, MODE (deepseek or claude),
# NEXT_TASK (the chooser's pick), FORCED_TASK (the escalated task, if any),
# REVIEW_VERDICT (approve, request_changes, skipped or
# error), REVIEW_MD (the review as Markdown) and FIXED (1 when AGENT_OUT holds a change Claude fixed
# after the first review rejected it; REVIEW_VERDICT is then the second review's).
set -euo pipefail

repo="$GITHUB_REPOSITORY"
branch="deepseek/run-${GITHUB_RUN_ID}"
summary() { echo "$*" >>"$GITHUB_STEP_SUMMARY"; }
mode="${MODE:-deepseek}"
verdict="${REVIEW_VERDICT:-error}"
case "$mode" in
  claude) agent_name="Claude agent (escalated task)" ;;
  *) agent_name="DeepSeek agent${AGENT_LANE:+ (lane $AGENT_LANE)}" ;;
esac

git config user.name "Lodestone ${agent_name%% (*}"
git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
git checkout -q -b "$branch"
git apply --index --binary "$AGENT_OUT/change.patch"

if ! bash "$GUARD" "$BASE_SHA" >"$RUNNER_TEMP/guard.txt" 2>&1; then
  summary "## Rejected by the guard"
  summary '```'
  summary "$(cat "$RUNNER_TEMP/guard.txt")"
  summary '```'
  cat "$RUNNER_TEMP/guard.txt"
  # The next run does not continue a change the guard rejected (agent.sh).
  mkdir -p "$RUNNER_TEMP/publish-out"
  cp "$RUNNER_TEMP/guard.txt" "$RUNNER_TEMP/publish-out/guard.txt"
  exit 1
fi

title="$(head -n 1 "$AGENT_OUT/PR_TITLE.txt" 2>/dev/null | tr -d '\r' |
  sed -E 's/^[[:space:]]+//; s/[[:space:]]+$//' | cut -c 1-120 || true)"
[ -n "$title" ] || title="$agent_name run ${GITHUB_RUN_ID}"
status="$(cat "$AGENT_OUT/status")"
# Read the staged backlog on this fresh runner. Even if the agent never wrote
# TASK.txt, a partial attempt needs a marker so that escalation still works.
if ! task="$(python3 -I "$CHOOSE" verify "$BASE_SHA" "$AGENT_OUT" 2>"$RUNNER_TEMP/incomplete.txt")"; then
  status=failed
  cat "$RUNNER_TEMP/incomplete.txt" >>"$AGENT_OUT/checks.md"
  task="${task:-${FORCED_TASK:-${NEXT_TASK:-}}}"
fi
if [ -z "$task" ]; then
  summary "No task could be identified. Left the patch in the agent artifact."
  exit 1
fi
task_marker="<!-- agent-task: $(python3 -I "$CHOOSE" key "$task") -->"

# For a change Claude fixed after the review: Claude's own edits (claude-fix.diff from fix.sh), so
# that the next agent runs can read what the review found and how it was fixed (the workflow puts
# recent ones in claude-fixes.md). Within what is left of GitHub's 65536-character body limit, cut
# at a line, in a fence longer than any backtick run in the diff. Never fails the run.
claude_fix_section() {
  local diff="$AGENT_OUT/claude-fix.diff" cut="$RUNNER_TEMP/claude-fix.cut" room fence='```'
  [ "${FIXED:-0}" = 1 ] || return 0
  if [ ! -s "$diff" ]; then
    summary "Claude fixed the change, but there is no claude-fix.diff to show in the PR."
    return 0
  fi
  room=$((60000 - $(wc -c <"$RUNNER_TEMP/body.md")))
  [ "$room" -gt 15000 ] && room=15000
  echo "## What Claude changed after the review"
  echo
  if [ "$room" -lt 1000 ]; then
    echo "(Too long for the PR description; see the agent-out-fixed artifact of the run.)"
    echo
    return 0
  fi
  if [ "$(wc -c <"$diff")" -gt "$room" ]; then
    head -c "$room" "$diff" | sed '$d' >"$cut"
  else
    cp "$diff" "$cut"
  fi
  while grep -qF -- "$fence" "$cut"; do fence="$fence\`"; done
  echo "${fence}diff"
  cat "$cut"
  echo "$fence"
  [ "$(wc -c <"$cut")" = "$(wc -c <"$diff")" ] || echo "(Cut at $room bytes.)"
  echo
}

{
  cat "$AGENT_OUT/PR_BODY.md" 2>/dev/null || echo "(The agent wrote no PR body.)"
  echo
  echo "---"
  echo "Automated change by the $agent_name. Run: $RUN_URL"
  echo
  if [ "${FIXED:-0}" = 1 ]; then
    echo "The first Claude review found blocking issues; Claude fixed them and the change was reviewed again."
    echo
  fi
  echo "Agent job checks: **$status**"
  echo
  cat "$AGENT_OUT/checks.md"
  echo
  echo "Guard: $(tail -n 1 "$RUNNER_TEMP/guard.txt")"
  echo
  echo "## Claude review"
  echo
  if [ "$status" != passed ]; then
    echo "Change incomplete or agent checks failed."
  else
    cat "$REVIEW_MD" 2>/dev/null || echo "(No review output.)"
  fi
  echo
} >"$RUNNER_TEMP/body.md"
claude_fix_section >>"$RUNNER_TEMP/body.md" || true
echo "$task_marker" >>"$RUNNER_TEMP/body.md"

git -c core.hooksPath=/dev/null commit -q -m "$title" -m "Automated change by the $agent_name. Run: $RUN_URL"
remote="https://x-access-token:${GH_TOKEN}@github.com/${repo}.git"

# Main moves while the agent, the review and CI run (other agents and Claude sessions merge
# meanwhile), so the branch is brought up to date with main before CI and again before the merge.
# Returns 1, leaving the branch as it was, when main cannot be merged cleanly.
sync_main() {
  git -c core.hooksPath=/dev/null fetch -q "$remote" main
  git merge-base --is-ancestor FETCH_HEAD HEAD && return 0
  if ! git -c core.hooksPath=/dev/null merge -q --no-edit -m "Merge main into $branch" FETCH_HEAD; then
    # Where only the backlog clashes, mostly a task ticked next to one that main added, choose.py
    # merges it task by task. CI runs on the result as on any other.
    if [ "$(git diff --name-only --diff-filter=U)" = docs/agent/BACKLOG.md ] &&
      python3 -I "$CHOOSE" merge-backlog && git add docs/agent/BACKLOG.md &&
      git -c core.hooksPath=/dev/null commit -q --no-edit; then
      return 0
    fi
    git merge --abort 2>/dev/null || git reset -q --hard HEAD
    return 1
  fi
}
conflict=0
sync_main || conflict=1
if [ "$conflict" = 1 ]; then
  # Without main merged in, the branch would sit on the old base, and GitHub refuses to let this
  # token create a branch whose workflow files differ from main's (no `workflows` permission), so
  # no PR can be opened. Nothing is published; the task stays open for the next run, which starts
  # from the new main.
  summary "## Not published: conflicts with main"
  summary "The change (agent checks: $status, review verdict: $verdict) does not merge cleanly with the current main. The task stays open for the next run."
  exit 1
fi
sha="$(git rev-parse HEAD)"
git -c core.hooksPath=/dev/null push -q "$remote" "HEAD:refs/heads/$branch"

gh label create deepseek --repo "$repo" --color 1f6feb --description "Change by the DeepSeek agent" 2>/dev/null || true
labels="deepseek"
if [ "$mode" = claude ]; then
  gh label create claude --repo "$repo" --color d97757 --description "Task escalated to Claude" 2>/dev/null || true
  labels="deepseek,claude"
fi
if [ "${FIXED:-0}" = 1 ]; then
  gh label create claude-fixed --repo "$repo" --color d97757 --description "Claude fixed issues found by the review" 2>/dev/null || true
  labels="$labels,claude-fixed"
fi
url="$(gh pr create --repo "$repo" --base main --head "$branch" --title "$title" --body-file "$RUNNER_TEMP/body.md" --label "$labels")"
num="${url##*/}"
summary "PR: $url"

close() {
  gh pr close "$num" --repo "$repo" --delete-branch --comment "$1"
  summary "Closed without merging: $1"
  exit 1
}
# A conflict with main is not the agent's failure: the label keeps choose.py from counting it
# towards escalation, and the task stays open for the next run, which starts from the new main.
close_conflict() {
  gh label create conflict --repo "$repo" --color d73a4a --description "Closed: conflicted with main" 2>/dev/null || true
  gh pr edit "$num" --repo "$repo" --add-label conflict || true
  close "$1"
}

[ "$status" = passed ] || close "The agent did not complete successfully or the checks failed (see the PR body)."
[ "$conflict" = 0 ] || close_conflict "The change conflicts with the current main, so it cannot be tested or merged. The task stays open for the next run."

# Runs the full CI on the branch head ($sha) and closes the PR when it fails.
run_ci() {
  gh workflow run ci.yml --repo "$repo" --ref "$branch"
  ci_run=""
  for _ in $(seq 1 30); do
    ci_run="$(gh run list --repo "$repo" --workflow ci.yml --branch "$branch" --event workflow_dispatch \
      --json databaseId,headSha --jq ".[] | select(.headSha == \"$sha\") | .databaseId" | head -n 1)"
    [ -n "$ci_run" ] && break
    sleep 10
  done
  [ -n "$ci_run" ] || close "CI could not be started on the branch."
  ci_url="https://github.com/${repo}/actions/runs/${ci_run}"
  if ! gh run watch "$ci_run" --repo "$repo" --exit-status --interval 30 >/dev/null; then
    record_ci_failure
    close "CI failed: $ci_url"
  fi
}

# Keeps the end of the failed CI jobs' logs for the next run of this task (the workflow uploads
# publish-out, and the next agent job continues the change with it). Never fails the run.
record_ci_failure() {
  mkdir -p "$RUNNER_TEMP/publish-out"
  {
    echo "CI failed on the PR branch: $ci_url"
    echo
    gh run view "$ci_run" --repo "$repo" --log-failed 2>/dev/null | cut -f3- |
      sed -E 's/^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z ?//' |
      grep -vE '^(\[command\]|Post job|Cleaning up|Temporarily overriding|Adding repository directory|##\[warning\]|http\.https)' |
      tail -n 150
  } >"$RUNNER_TEMP/publish-out/ci-failure.md" 2>/dev/null || true
}

run_ci
if [ "$verdict" = approve ] || [ "$verdict" = skipped ]; then
  # Before merging, take in what reached main during CI and test the result again, at most twice
  # more; after that the last green run stands and GitHub's own merge checks for conflicts.
  # Another round only starts while there is time for it: CI takes up to about 40 minutes, and a
  # publish job that hits its timeout is cancelled, which leaves the PR open and stops the chain
  # without a merge.
  for _ in 1 2; do
    if [ "$SECONDS" -ge $((${PUBLISH_RETEST_BEFORE_MIN:-110} * 60)) ]; then
      summary "No time left to merge main and run CI again; merging on the last green run ($ci_url)."
      break
    fi
    sync_main || close_conflict "Main changed during CI and now conflicts with this change. The task stays open for the next run. Last CI: $ci_url"
    [ "$(git rev-parse HEAD)" = "$sha" ] && break
    sha="$(git rev-parse HEAD)"
    git -c core.hooksPath=/dev/null push -q "$remote" "HEAD:refs/heads/$branch"
    summary "Merged main into the branch during CI; running CI again."
    run_ci
  done
fi

case "$verdict" in
  approve | skipped)
    gh pr merge "$num" --repo "$repo" --merge --delete-branch --match-head-commit "$sha"
    summary "Merged after green CI ($ci_url) and Claude review: $verdict"
    ;;
  request_changes)
    close "The Claude review requested changes (see the review in the PR body). CI: $ci_url"
    ;;
  *)
    # The review could not run (API error, refusal): never merge unreviewed, leave it for a person.
    gh label create needs-review --repo "$repo" --color fbca04 --description "Needs a human review" 2>/dev/null || true
    gh pr edit "$num" --repo "$repo" --add-label needs-review
    gh pr comment "$num" --repo "$repo" --body "CI is green, but the Claude review could not be completed, so this PR was not merged automatically. Review it by hand."
    summary "Left open for a human review: the Claude review result was '$verdict'."
    ;;
esac
