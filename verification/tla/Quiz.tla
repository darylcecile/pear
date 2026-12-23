------------------------------- MODULE Quiz -------------------------------
EXTENDS Integers

CONSTANT GuardMinimum
VARIABLES phase, score

vars == <<phase, score>>

Init == /\ phase = "Answering"
        /\ score = 0

Submit(s) == /\ phase = "Answering"
             /\ s \in 0..100
             /\ phase' = "Scored"
             /\ score' = s

Continue == /\ phase = "Scored"
            /\ score >= GuardMinimum
            /\ phase' = "Completed"
            /\ UNCHANGED score

Next == \/ \E s \in 0..100: Submit(s)
        \/ Continue
        \/ UNCHANGED vars

Spec == Init /\ [][Next]_vars

TypeOK == /\ phase \in {"Answering", "Scored", "Completed"}
          /\ score \in 0..100

\* Keep the requirement independent of the implementation's guard.
PassingCompletion == phase = "Completed" => score >= 80
=============================================================================
