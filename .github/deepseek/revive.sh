#!/usr/bin/env bash
# Restarts the other agent lanes whose chain of runs stopped. A lane chains only after a run that
# produced a change, so a failed or idle run ends its chain, and GitHub's cron rarely starts a
# scheduled run. Run from the `next` job of a lane on a checkout of main, after its own next run
# was started.
#
# A lane is restarted when: it is listed in AGENT_LANES and known; no run of it is queued or in
# progress (run titles name the lane: `DeepSeek agent (LANE)`); choose.py gives it a task (an idle
# lane is not started); and its last three runs did not all fail (a broken lane waits for a person
# or the schedule instead of burning runner time). Expects AGENT_LANE, AGENT_LANES and GH_REPO; uses
# gh and jq. Never fails the job: a lane it cannot check is left alone.
set -uo pipefail

choose="${CHOOSE:-.github/deepseek/choose.py}"
backlog="${BACKLOG:-docs/agent/BACKLOG.md}"

errors="$(mktemp)"
if ! runs="$(gh api "repos/$GH_REPO/actions/workflows/deepseek-agent.yml/runs?per_page=50" \
    --jq '[.workflow_runs[] | {title: .display_title, status, conclusion}]' 2>"$errors")"; then
  echo "Could not list runs: $(cat "$errors")"
  exit 0
fi

IFS=',' read -r -a lanes <<<"$AGENT_LANES"
for lane in "${lanes[@]}"; do
  lane="${lane// /}"
  [ -n "$lane" ] && [ "$lane" != "$AGENT_LANE" ] || continue
  case "$lane" in
    openscale | runcomputer) ;;
    *) echo "Unknown lane $lane: skipped"; continue ;;
  esac
  mine="$(jq --arg t "DeepSeek agent ($lane)" '[.[] | select(.title == $t)]' <<<"$runs")"
  if [ "$(jq '[.[] | select(.status != "completed")] | length' <<<"$mine")" != 0 ]; then
    echo "Lane $lane has a run queued or in progress."
    continue
  fi
  # The newest three finished runs (the API lists newest first). A cancelled or skipped run, such
  # as a queued run replaced in the concurrency group, says nothing about the lane.
  last="$(jq '[.[] | select(.conclusion != "cancelled" and .conclusion != "skipped")] | .[:3]' \
    <<<"$mine")"
  if [ "$(jq 'length' <<<"$last")" = 3 ] && [ "$(jq '[.[] | select(.conclusion == "failure" or
      .conclusion == "timed_out" or .conclusion == "startup_failure")] | length' <<<"$last")" = 3 ]; then
    echo "Lane $lane failed its last three runs: not restarted (see its runs)."
    echo "Lane $lane failed its last three runs and was not restarted." >>"${GITHUB_STEP_SUMMARY:-/dev/null}"
    continue
  fi
  mode="$(GITHUB_OUTPUT= python3 -I "$choose" decide --backlog "$backlog" --prs /dev/null --lane "$lane" \
    --lanes "$AGENT_LANES" | sed -n 's/^mode=//p')"
  case "$mode" in
    deepseek | claude) ;;
    idle) echo "Lane $lane has no task of its own."; continue ;;
    *) echo "Could not choose a task for lane $lane: not restarted."; continue ;;
  esac
  echo "Restarting lane $lane."
  gh workflow run deepseek-agent.yml --ref main -f lane="$lane" || echo "Could not start lane $lane."
done
exit 0
