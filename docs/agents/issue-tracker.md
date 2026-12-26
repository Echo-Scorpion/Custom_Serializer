# GitHub Issues

Use `gh` from the repository root. Before the first write in a session, check that `gh repo view --json nameWithOwner --jq .nameWithOwner` returns `Echo-Scorpion/Custom_Serializer`. If it differs, confirm the target with the user.

**PRs as a request surface: no.** Triage issues only. If a number is ambiguous, check `gh pr view <n>` before treating it as an issue.

## Specs and tickets

- Publish a spec or ticket with `gh issue create --title "..." --body-file <file>`. Use `--body-file -` for standard input.
- Fetch a ticket with `gh issue view <n> --json number,title,body,labels,comments`.
- List work with `gh issue list --state open --json number,title,labels`. Filter with `--label` as needed.
- Change the triage state with `gh issue edit <n> --remove-label <old> --add-label <new>`. Use the [triage labels](triage-labels.md). Omit the removal flag on first assignment.
- Explain the outcome with `gh issue comment <n> --body "..."`. If the issue is still open, close it with `gh issue close <n>`.

## Sub-issues and blockers

Use GitHub's native relationships. In the commands below, substitute issue numbers for `<parent>` and `<child>`. For each ID field, get the numeric database ID of the referenced issue with `gh api 'repos/{owner}/{repo}/issues/<n>' --jq .id`.

- Attach a child to its parent with `gh api --method POST 'repos/{owner}/{repo}/issues/<parent>/sub_issues' -F sub_issue_id=<child-id>`.
- Record a blocker with `gh api --method POST 'repos/{owner}/{repo}/issues/<child>/dependencies/blocked_by' -F issue_id=<blocker-id>`.
- Count open blockers with `gh api 'repos/{owner}/{repo}/issues/<child>' --jq .issue_dependencies_summary.blocked_by`. Work can start when all blockers are closed.

If GitHub lacks a relationship type, put `Part of #<parent>` or `Blocked by: #<n>, #<n>` at the top of the child body. For manual links, check each blocker's state.

## Wayfinding

For `/wayfinder`, use a `wayfinder:map` issue and ordered sub-issues. Give each child one label from `wayfinder:research`, `wayfinder:prototype`, `wayfinder:grilling`, or `wayfinder:task`. Create missing wayfinding labels when first needed. Keep these issues outside the triage queue.

Read the children in map order with `gh api --paginate 'repos/{owner}/{repo}/issues/<map>/sub_issues'`. If using manual links, keep an ordered task list in the map. Claim the first open, unassigned child with no open blockers using `gh issue edit <n> --add-assignee "@me"`. Comment with the answer, close the child, then add a short decision and a link under `## Decisions so far` on the map.
