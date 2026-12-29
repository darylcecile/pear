----------------------------- MODULE AsyncGroup -----------------------------
\* One group: the first `async` call creates it, or a written scope does.
\* A settled status means that the child has already finished its own cleanup.
EXTENDS Naturals, Sequences

CONSTANT Defect
ASSUME Defect \in {"none", "err-cancels", "early-release", "lost-error"}

Tasks == {"a", "b"}
Kinds == {"async", "spawn"}
None == "none"
Body == "body"
Settled == {"Ok", "Err", "Cancelled"}
Active == {"Running", "CancelRequested"}

VARIABLES
    written,   \* The group is a written scope, not an automatic group.
    stage,     \* Body, Joining, Released (owners), Exited.
    kind, status, handle,
    errors,    \* Async errors in the order in which the calls returned.
    failure,   \* The error that the group reports, or None.
    cause      \* How that error failed the group.
vars == <<written, stage, kind, status, handle, errors, failure, cause>>

Init == /\ written \in BOOLEAN
        /\ stage = "Body"
        /\ kind = [t \in Tasks |-> None]
        /\ status = [t \in Tasks |-> "Unstarted"]
        /\ handle = [t \in Tasks |-> "Held"]
        /\ errors = <<>>
        /\ failure = None
        /\ cause = None

RequestCancel(statuses) ==
    [t \in Tasks |->
        IF statuses[t] = "Running" THEN "CancelRequested" ELSE statuses[t]]

KeepFirst(source, reason) ==
    /\ failure' = IF failure = None THEN source ELSE failure
    /\ cause' = IF failure = None THEN reason ELSE cause

CanStart(t) == stage = "Body" /\ failure = None /\ status[t] = "Unstarted"

Start(t, k) ==
    /\ CanStart(t)
    /\ k = "spawn" => written
    /\ kind' = [kind EXCEPT ![t] = k]
    /\ status' = [status EXCEPT ![t] = "Running"]
    /\ UNCHANGED <<written, stage, handle, errors, failure, cause>>

Succeed(t) ==
    /\ status[t] \in Active
    /\ status' = [status EXCEPT ![t] = "Ok"]
    /\ UNCHANGED <<written, stage, kind, handle, errors, failure, cause>>

AcknowledgeCancel(t) ==
    /\ status[t] = "CancelRequested"
    /\ status' = [status EXCEPT ![t] = "Cancelled"]
    /\ UNCHANGED <<written, stage, kind, handle, errors, failure, cause>>

\* Event 1: an async call returns Err. This only stores a result.
AsyncErr(t) ==
    /\ kind[t] = "async"
    /\ status[t] \in Active
    /\ LET stored == [status EXCEPT ![t] = "Err"] IN
       status' = IF Defect = "err-cancels" THEN RequestCancel(stored) ELSE stored
    /\ errors' = Append(errors, t)
    /\ UNCHANGED <<written, stage, kind, handle, failure, cause>>

\* A spawn error keeps its existing rule: it fails the group at once.
SpawnErr(t) ==
    /\ kind[t] = "spawn"
    /\ status[t] \in Active
    /\ status' = RequestCancel([status EXCEPT ![t] = "Err"])
    /\ KeepFirst(t, "spawn")
    /\ UNCHANGED <<written, stage, kind, handle, errors>>

\* Event 2: the body gets the result with `await`.
Observe(t) ==
    /\ stage = "Body"
    /\ status[t] \in {"Ok", "Err"}
    /\ handle[t] = "Held"
    /\ handle' = [handle EXCEPT ![t] = "Observed"]
    /\ UNCHANGED <<written, stage, kind, status, errors, failure, cause>>

Discard(t) ==
    /\ stage = "Body"
    /\ status[t] # "Unstarted"
    /\ handle[t] = "Held"
    /\ handle' = [handle EXCEPT ![t] = "Dropped"]
    /\ UNCHANGED <<written, stage, kind, status, errors, failure, cause>>

\* Event 3: an error leaves the body. The source is an observed Err or an
\* error from a direct call. The error is recorded before any join.
Propagate(source) ==
    /\ stage = "Body"
    /\ source # Body => status[source] = "Err" /\ handle[source] = "Observed"
    /\ KeepFirst(source, "propagated")
    /\ status' = RequestCancel(status)
    /\ stage' = "Joining"
    /\ UNCHANGED <<written, kind, handle, errors>>

\* The normal end or an early successful return. It requests no cancellation.
Return ==
    /\ stage = "Body"
    /\ stage' = "Joining"
    /\ UNCHANGED <<written, kind, status, handle, errors, failure, cause>>

AllStopped == \A t \in Tasks: status[t] \in Settled \cup {"Unstarted"}

ReleaseOwners ==
    /\ stage = "Joining"
    /\ AllStopped \/ Defect = "early-release"
    /\ stage' = "Released"
    /\ UNCHANGED <<written, kind, status, handle, errors, failure, cause>>

Unobserved == SelectSeq(errors, LAMBDA t: handle[t] # "Observed")

Exit ==
    /\ stage = "Released"
    /\ stage' = "Exited"
    /\ IF Unobserved = <<>> \/ Defect = "lost-error"
       THEN UNCHANGED <<failure, cause>>
       ELSE KeepFirst(Head(Unobserved), "unobserved")
    /\ UNCHANGED <<written, kind, status, handle, errors>>

Settle(t) == Succeed(t) \/ AcknowledgeCancel(t) \/ AsyncErr(t) \/ SpawnErr(t)

Next ==
    \/ \E t \in Tasks, k \in Kinds: Start(t, k)
    \/ \E t \in Tasks: Settle(t) \/ Observe(t) \/ Discard(t)
    \/ \E source \in Tasks \cup {Body}: Propagate(source)
    \/ Return
    \/ ReleaseOwners
    \/ Exit
    \/ UNCHANGED vars

Spec == Init /\ [][Next]_vars

\* Fairness is an extra assumption for progress, not for safety.
FairSpec == /\ Spec
            /\ WF_vars(Return)
            /\ \A t \in Tasks: WF_vars(Settle(t))
            /\ WF_vars(ReleaseOwners)
            /\ WF_vars(Exit)

TypeOK ==
    /\ written \in BOOLEAN
    /\ stage \in {"Body", "Joining", "Released", "Exited"}
    /\ kind \in [Tasks -> Kinds \cup {None}]
    /\ status \in [Tasks -> Settled \cup Active \cup {"Unstarted"}]
    /\ handle \in [Tasks -> {"Held", "Observed", "Dropped"}]
    /\ errors \in {<<>>} \cup [1..1 -> Tasks] \cup [1..2 -> Tasks]
    /\ failure \in Tasks \cup {Body, None}
    /\ cause \in {None, "spawn", "propagated", "unobserved"}

OwnersOutliveTasks == stage \in {"Released", "Exited"} => AllStopped
SpawnNeedsWrittenScope == (\E t \in Tasks: kind[t] = "spawn") => written
ObservedOnlyWhenReturned ==
    \A t \in Tasks: handle[t] = "Observed" => status[t] \in {"Ok", "Err"}

GroupCancels == cause \in {"spawn", "propagated"}
CancellationHasCause ==
    (\E t \in Tasks: status[t] \in {"CancelRequested", "Cancelled"}) =>
        GroupCancels
FailureRequestsCancellation ==
    GroupCancels => \A t \in Tasks: status[t] # "Running"

FailureMatchesCause ==
    CASE cause = None -> failure = None
      [] cause = "spawn" -> kind[failure] = "spawn" /\ status[failure] = "Err"
      [] cause = "propagated" ->
            failure = Body \/ (status[failure] = "Err" /\ handle[failure] = "Observed")
      [] cause = "unobserved" ->
            /\ stage = "Exited"
            /\ kind[failure] = "async"
            /\ status[failure] = "Err"
            /\ handle[failure] # "Observed"

\* A successful exit means that the body got every Err.
NoSilentError ==
    (stage = "Exited" /\ failure = None) =>
        \A t \in Tasks: status[t] = "Err" => handle[t] = "Observed"
FirstUnobservedWins ==
    cause = "unobserved" =>
        \E i \in 1..Len(errors):
            /\ errors[i] = failure
            /\ \A j \in 1..(i - 1): handle[errors[j]] = "Observed"

FirstFailureWins ==
    [][failure # None => failure' = failure /\ cause' = cause]_vars
\* Neither a stored Err nor `await` changes a sibling or the group.
ErrAndAwaitAreLocal ==
    [][\A t \in Tasks:
        \/ kind[t] = "async" /\ status[t] # "Err" /\ status'[t] = "Err"
        \/ handle[t] # "Observed" /\ handle'[t] = "Observed"
        => /\ failure' = failure
           /\ stage' = stage
           /\ \A other \in Tasks \ {t}: status'[other] = status[other]]_vars
EventuallyExited == <>(stage = "Exited")
=============================================================================
