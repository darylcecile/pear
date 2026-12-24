# Write and check Pear with an agent

Give an agent the task, the entry file and the expected result.
Specify the target and the external operations that the program can use.
Use the same compiler reports for human review and automated edits.
Pear does not need a model or an AI service to run.

## State the rule in the program

For example, give the agent this task:

> Accept scores from 0 to 100. Allow progress at 80 or above.
> Reject invalid input. Test 79, 80 and 101. Do not read a live file.

Use a [refinement](language.md#07-refinement-types-and-results) for the range.
Use a [state transition](language.md#08-state-transitions) for permission to continue.
Keep the required threshold in a separate model rule.
If an edit changes the implementation to 79, the model can detect the error.

Use `uses` and `fails` to show external requirements and errors at public boundaries.
Use `ref`, `mut` and `take` to specify what a call can do to a value.
These contracts help an agent check a change without guessing from function names.

## Read the diagnostic before applying an edit

Run this negative example from the repository root. Expect exit code `1`.

```sh
pear check examples/error_score_input.pr --json
```

The diagnostic contains these fields:

```json
{
  "code": "P104",
  "file": "examples/error_score_input.pr",
  "range": [5, 17, 5, 20],
  "message": "Expected __main__.Score. Found Int.",
  "review": true
}
```

The range selects `raw`. Lines and columns start at 1.
Count Unicode code points, not bytes. Exclude the end position.
Check that the file still matches the report before you change it.

An `edit` is a suggestion. It can contain an incomplete error branch.
Decide what invalid input means. Do not change an invalid score to a passing one.
To return `false` on invalid input, replace the body of `inspect` with:

```pear
match Score.check(raw) {
  Ok(score) => passed(score)
  Err(reason) => false
}
```

To distinguish invalid input from a low score, propagate the error instead.
See [the checked conversion](../examples/refinement_try.pr).

## Check the proof separately

```sh
pear check examples/error_model_unguarded.pr --json
pear check examples/model_guarded.pr --json
```

The first program has no type errors. It still fails.
Read `proofs[].trace`: `Submit(0)` reaches `Scored(0)`.
`Continue()` then reaches `Completed(0)`. Add a guard to `Continue`.
The second program has 123 reachable states, including 21 completed states.
Check `reachable` even for a proof. A guard that blocks everyone can satisfy a safety rule.

| Status | Action |
| --- | --- |
| `violation` | Read the trace. Fix the transition or the incorrect requirement. |
| `incomplete` | Read `reason`. Check the domain, supported expressions and search limit. |
| `proved` | Check that the model covers the intended states and inputs. |

## Review the change

```sh
pear expand examples/web/main.pr --json
pear fmt examples/testing --check
pear lint examples/testing --json
pear test examples/testing --json
```

Inspect `expansions` before you rely on generated names.
Check the exit code, `ok`, diagnostics and required proof results.
For tests, check the count and the individual results. Do not accept an empty suite.
`reused` and `repeated` describe compiler work, not test outcomes.

Use [Replay](tools.md#record-and-replay-effects) to supply saved effect results.
Recording performs live operations. Review arguments and file contents before sharing a recording.
Test real host capabilities separately. See [Tools](tools.md) for exit codes.
