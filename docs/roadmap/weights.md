# Implementation PRs and weights

**English** · [한국어](weights.ko.md "구현 PR 단위와 가중치 한국어판") · [Tasks and dependencies](README.md#dependencies "Find prerequisite results") · [Totals](#totals "Initial release and full product scope") · [PR evidence](coverage.md#features "See what counted")

**Proposed baseline r1** · The [engine tables](engine.md "Investigations, storage, evaluation and recovery") and [editor tables](editor.md "Editing, reuse and collaboration") group work by independently reviewable outcome. Approval of this roadmap establishes the first set of units and estimates. Assess elapsed time and readiness separately.

<a id="selection"></a>

## Choosing a unit

1. Check the parent task’s dependencies. Before implementation, pick **one row** with an acceptance condition and verification method. If a [PR already owns it](coverage.md#features "Assignments and credited results"), finish the work in that PR. Keep the PR open until it meets the full condition.
2. Under [live file updates](editor.md#task-3d "The experience both rows must deliver"), review [showing a valid save](editor.md#unit-3d-1 "Indicate the location and preserve selection and zoom") and [resuming editing](editor.md#unit-3d-2 "Continue editing on top of the saved change") separately. Showing new text while losing the selection fails the first row. Preserving selection earns no separate points.
3. If a row is too large to review, propose a split before implementation. Map old IDs to new ones and explain conditions, dependencies, verification, estimates and changes to credited work. Update both editions, the baseline version and totals in an approved [support PR](coverage.md#support "Review scope changes separately from implementation"). Retain the parent for totals only. Keep earlier reports on their original baseline. Follow the same process for changes to IDs, conditions or weights even if the row stays intact.

<a id="scale"></a>

## Estimation

Multiply workload W by difficulty D for each implementation row. Choose the highest applicable level on each axis needed to demonstrate the outcome. Estimate existing capabilities as if implementing them from scratch.

| Axis | Value | Basis |
| --- | ---: | --- |
| W | 2 | Cover the behavior and its edge cases in one module. |
| W | 3 | Integrate multiple modules or interfaces. |
| W | 5 | Work across processes, the operating system or the running app. |
| D | 2 | Verify controlled inputs, state transitions and exceptions. |
| D | 3 | Verify concurrency, permissions, recovery or operating system behavior. |

<a id="totals"></a>

## Scope for review

The full product includes the initial release. The [assets and media](editor.md#task-4a "Basic reuse and media behavior") and [design packages](editor.md#task-4b "Basic libraries and whole projects as packages") tables identify the launch subset. [In-app agents, external MCP and shared skills](acceptance.md#policy "Session and permission checks at launch") are all required at launch.

| Parent task and work table | Launch rows | Points | Launch share | All rows | Points | Full share |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [2A · Flow sources](engine.md#task-2a "Reopen an incomplete design without losing references.") | 3 | 18 | 2.70% | 3 | 18 | 2.39% |
| [2B · Path editing](engine.md#task-2b "Edit one visit without affecting the other visits.") | 3 | 16 | 2.40% | 3 | 16 | 2.12% |
| [2C · Resolved design](engine.md#task-2c "Compare the result across layout, drawing, hit testing and preview.") | 7 | 42 | 6.30% | 7 | 42 | 5.58% |
| [2D · Navigation and handoff](engine.md#task-2d "Find a definition and explain a return path from the source.") | 3 | 22 | 3.30% | 3 | 22 | 2.92% |
| [2E · Recovery](engine.md#task-2e "Recover one edit spanning a Flow and a screen.") | 3 | 45 | 6.75% | 3 | 45 | 5.98% |
| [3A · Basic editing](editor.md#task-3a "Create a Git project and edit a screen, component and element.") | 8 | 100 | 14.99% | 8 | 100 | 13.28% |
| [3B · Three editing modes](editor.md#task-3b "Keep the same visit selected across Scenario, User Flow and Flow.") | 4 | 40 | 6.00% | 4 | 40 | 5.31% |
| [3C · Experience review](editor.md#task-3c "Compare what people can do after success, cancellation and expiry.") | 3 | 31 | 4.65% | 3 | 31 | 4.12% |
| [3D · Live file updates](editor.md#task-3d "Show the latest valid saved change at the current visit.") | 2 | 30 | 4.50% | 2 | 30 | 3.98% |
| [4A · Assets and media](editor.md#task-4a "Reuse imported assets and replace a source without replacing the element.") | 3 | 26 | 3.90% | 7 | 76 | 10.09% |
| [4B · Design packages](editor.md#task-4b "Reuse a verification Flow and a design system across projects.") | 2 | 21 | 3.15% | 5 | 57 | 7.57% |
| [4C · Git collaboration](editor.md#task-4c "Review and merge independent edits by user path.") | 8 | 111 | 16.64% | 8 | 111 | 14.74% |
| [4D · Agent collaboration](editor.md#task-4d "Review an edit with evidence and control its approval and undo.") | 11 | 165 | 24.74% | 11 | 165 | 21.91% |
| **Total** | **60** | **667** | **100%** | **67** | **753** | **100%** |

Shares are rounded to two decimal places. Exclude [four investigations](README.md#first "Examples, integration history, readers and measurement"), documentation, tooling and other support work. Also exclude [optional and deferred decisions](README.md#optional "Capabilities outside the required experience").

<a id="credit"></a>

## Share and credited progress

[Displaying an external save](editor.md#unit-3d-1 "Visible feedback after a save from another tool") carries 15 points. Its shares are 15/667 (2.25%) at launch, 15/753 (1.99%) for the full product, 15/30 (50%) for the parent and 15/15 for the row. Credit is zero at every level until verified and merged. This is a calculation example.

- Count a row once, after verifying every condition and merging into `develop`. List open PRs and work without [a decision and evidence](coverage.md#report "Compare the PR with the merge record") separately. Rows beyond launch count only toward the full product.
- Compare IDs, weights and merge evidence during review. The current [PR body validator](../../tools/xtask/src/pr_body.rs "Decision structure and WBS evidence checks") does not detect duplicate roadmap IDs or calculate points.
- [First use](acceptance.md#first-use "Complete sign-up independently"), [launch](acceptance.md#release "Collaboration, performance and recovery in the app") and [product acceptance](acceptance.md#product "Test packages and collaboration together") also require their respective end-to-end checks. Keep each decision open until those checks pass, even if all individual PRs have merged.
