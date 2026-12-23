------------------------------- MODULE Tasks -------------------------------
EXTENDS FiniteSets

Tasks == {"a", "b"}
NoError == "none"
StoppedStates == {"Succeeded", "Failed", "Cancelled"}

VARIABLES phase, status, awaited, firstFailure
vars == <<phase, status, awaited, firstFailure>>

Init == /\ phase = "Open"
        /\ status = [t \in Tasks |-> "Unstarted"]
        /\ awaited = {}
        /\ firstFailure = NoError

Spawn(t) ==
    /\ phase = "Open"
    /\ status[t] = "Unstarted"
    /\ status' = [status EXCEPT ![t] = "Running"]
    /\ UNCHANGED <<phase, awaited, firstFailure>>

Close == /\ phase = "Open"
         /\ phase' = "Joining"
         /\ UNCHANGED <<status, awaited, firstFailure>>

Succeed(t) ==
    /\ status[t] \in {"Running", "CancelRequested"}
    /\ status' = [status EXCEPT ![t] = "Succeeded"]
    /\ UNCHANGED <<phase, awaited, firstFailure>>

Fail(t) ==
    /\ status[t] \in {"Running", "CancelRequested"}
    /\ status' =
        [other \in Tasks |->
            IF other = t THEN "Failed"
            ELSE IF status[other] = "Running" THEN "CancelRequested"
            ELSE status[other]]
    /\ firstFailure' = IF firstFailure = NoError THEN t ELSE firstFailure
    /\ phase' = "Cancelling"
    /\ UNCHANGED awaited

Cancel(t) ==
    /\ status[t] = "CancelRequested"
    /\ status' = [status EXCEPT ![t] = "Cancelled"]
    /\ UNCHANGED <<phase, awaited, firstFailure>>

Await(t) ==
    /\ phase # "Exited"
    /\ status[t] \in StoppedStates
    /\ t \notin awaited
    /\ awaited' = awaited \cup {t}
    /\ UNCHANGED <<phase, status, firstFailure>>

AllStopped == \A t \in Tasks: status[t] \in StoppedStates \cup {"Unstarted"}

Exit == /\ phase \in {"Joining", "Cancelling"}
        /\ AllStopped
        /\ phase' = "Exited"
        /\ UNCHANGED <<status, awaited, firstFailure>>

Settle(t) == Succeed(t) \/ Fail(t) \/ Cancel(t)

Next ==
    \/ \E t \in Tasks: Spawn(t)
    \/ Close
    \/ \E t \in Tasks: Settle(t)
    \/ \E t \in Tasks: Await(t)
    \/ Exit
    \/ UNCHANGED vars

Spec == Init /\ [][Next]_vars

\* Fairness is an extra assumption for progress, not for safety.
FairSpec == /\ Spec
            /\ WF_vars(Close)
            /\ \A t \in Tasks: WF_vars(Settle(t))
            /\ WF_vars(Exit)

TypeOK ==
    /\ phase \in {"Open", "Joining", "Cancelling", "Exited"}
    /\ status \in [Tasks -> StoppedStates \cup
                             {"Unstarted", "Running", "CancelRequested"}]
    /\ awaited \subseteq Tasks
    /\ firstFailure \in Tasks \cup {NoError}

NoExitBeforeStop == phase = "Exited" => AllStopped
AwaitOnlyStopped == \A t \in awaited: status[t] \in StoppedStates
FailureIsRetained ==
    firstFailure # NoError =>
        /\ status[firstFailure] = "Failed"
        /\ phase \in {"Cancelling", "Exited"}
FailureRequestsCancellation ==
    firstFailure # NoError => \A t \in Tasks: status[t] # "Running"
CancellationHasCause ==
    (\E t \in Tasks: status[t] \in {"CancelRequested", "Cancelled"}) =>
        firstFailure # NoError
FirstFailureWins ==
    [][firstFailure # NoError => firstFailure' = firstFailure]_vars
EventuallyExited == <>(phase = "Exited")
=============================================================================
