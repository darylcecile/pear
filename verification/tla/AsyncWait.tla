------------------------------ MODULE AsyncWait ------------------------------
\* One lightweight task, two workers, and at most two waits in its body.
\* Cleanup can add one wait for host operations that still use a buffer.
EXTENDS FiniteSets, Naturals, Sequences

CONSTANT Defect
ASSUME Defect \in {"none", "lost-wake", "wake-running", "early-release"}

Workers == {"w1", "w2"}
BodyWaits == 1..2
CleanupWait == 3
Waits == BodyWaits \cup {CleanupWait}
Sources == {"io", "timer"}
Owners == <<"socket", "buffer">>  \* In acquisition order.

VARIABLES
    queued,    \* The task is in the ready queue.
    runners,   \* Workers that execute the frame now.
    mode,      \* Body, Cleanup, Finished.
    pause,     \* None, Registered (still on a worker), Waiting (off it).
    wait,      \* The current registration, or 0.
    winner,    \* What completed each registration.
    arrived,   \* Host notifications that were delivered, including late ones.
    cancel, outcome,
    hostUses,  \* Registrations whose host operation can still use the buffer.
    owned,     \* Resources that the frame owns.
    frame      \* Live, Released.
schedule == <<queued, runners>>
memory == <<owned, frame>>
vars == <<queued, runners, mode, pause, wait, winner, arrived, cancel, outcome,
          hostUses, owned, frame>>

Init == /\ queued = TRUE
        /\ runners = {}
        /\ mode = "Body"
        /\ pause = "None"
        /\ wait = 0
        /\ winner = [i \in Waits |-> "unused"]
        /\ arrived = {}
        /\ cancel = FALSE
        /\ outcome = "none"
        /\ hostUses = {}
        /\ owned = Owners
        /\ frame = "Live"

\* No guard excludes a second worker. Exclusive resume must follow from the
\* rule that only a parked task enters the ready queue.
Resume(w) ==
    /\ queued
    /\ queued' = FALSE
    /\ runners' = runners \cup {w}
    /\ pause' = IF pause = "Waiting" THEN "None" ELSE pause
    /\ UNCHANGED <<mode, wait, winner, arrived, cancel, outcome, hostUses, memory>>

Executes(w) == w \in runners /\ pause = "None"

\* A request that came before this registration completes it at once.
Register(w) ==
    /\ Executes(w)
    /\ mode = "Body"
    /\ wait + 1 \in BodyWaits
    /\ wait' = wait + 1
    /\ winner' = [winner EXCEPT ![wait + 1] = IF cancel THEN "cancel" ELSE "pending"]
    /\ hostUses' = hostUses \cup {wait + 1}
    /\ pause' = "Registered"
    /\ UNCHANGED <<schedule, mode, arrived, cancel, outcome, memory>>

\* Give up the worker. An event that came after registration requeues the task.
Yield(w) ==
    /\ w \in runners
    /\ pause = "Registered"
    /\ runners' = runners \ {w}
    /\ pause' = "Waiting"
    /\ queued' = (winner[wait] # "pending" /\ Defect # "lost-wake")
    /\ UNCHANGED <<mode, wait, winner, arrived, cancel, outcome, hostUses, memory>>

\* The first event completes registration i. Later events change nothing.
Complete(i, source) ==
    /\ winner' = [winner EXCEPT ![i] = source]
    /\ queued' = (queued \/ pause = "Waiting" \/ Defect = "wake-running")

HostEvent(i, source) ==
    /\ winner[i] # "unused"
    /\ <<i, source>> \notin arrived
    /\ arrived' = arrived \cup {<<i, source>>}
    /\ IF winner[i] = "pending"
       THEN Complete(i, source)
       ELSE UNCHANGED <<winner, queued>>
    /\ hostUses' = IF source = "io" /\ winner[i] = "pending"
                   THEN hostUses \ {i} ELSE hostUses
    /\ UNCHANGED <<runners, mode, pause, wait, cancel, outcome, memory>>

\* A request is not completion. It completes only a wait in the body.
RequestCancel ==
    /\ ~cancel
    /\ mode # "Finished"
    /\ cancel' = TRUE
    /\ IF wait \in BodyWaits /\ winner[wait] = "pending"
       THEN Complete(wait, "cancel")
       ELSE UNCHANGED <<winner, queued>>
    /\ UNCHANGED <<runners, mode, pause, wait, arrived, outcome, hostUses, memory>>

BeginCleanup(w) ==
    /\ Executes(w)
    /\ mode = "Body"
    /\ mode' = "Cleanup"
    /\ outcome' \in {"Returned"} \cup (IF cancel THEN {"Cancelled"} ELSE {})
    /\ UNCHANGED <<schedule, pause, wait, winner, arrived, cancel, hostUses, memory>>

\* Cleanup also gives up its worker while a host operation uses the buffer.
RegisterCleanup(w) ==
    /\ Executes(w)
    /\ mode = "Cleanup"
    /\ hostUses # {}
    /\ wait' = CleanupWait
    /\ winner' = [winner EXCEPT ![CleanupWait] = "pending"]
    /\ pause' = "Registered"
    /\ UNCHANGED <<schedule, mode, arrived, cancel, outcome, hostUses, memory>>

\* The host confirms that an abandoned operation no longer uses the buffer.
HostStop(i) ==
    /\ i \in hostUses
    /\ winner[i] \in {"timer", "cancel"}
    /\ hostUses' = hostUses \ {i}
    /\ IF hostUses' = {} /\ winner[CleanupWait] = "pending"
       THEN Complete(CleanupWait, "stopped")
       ELSE UNCHANGED <<winner, queued>>
    /\ UNCHANGED <<runners, mode, pause, wait, arrived, cancel, outcome, memory>>

ReleaseResource(w) ==
    /\ Executes(w)
    /\ mode = "Cleanup"
    /\ hostUses = {}
    /\ owned # <<>>
    /\ owned' = SubSeq(owned, 1, Len(owned) - 1)
    /\ UNCHANGED <<schedule, mode, pause, wait, winner, arrived, cancel, outcome,
                   hostUses, frame>>

Finish(w) ==
    /\ Executes(w)
    /\ mode = "Cleanup"
    /\ hostUses = {}
    /\ owned = <<>>
    /\ mode' = "Finished"
    /\ runners' = runners \ {w}
    /\ UNCHANGED <<queued, pause, wait, winner, arrived, cancel, outcome, hostUses,
                   memory>>

ReleaseFrame ==
    /\ frame = "Live"
    /\ mode = "Finished" \/ (cancel /\ Defect = "early-release")
    /\ frame' = "Released"
    /\ UNCHANGED <<schedule, mode, pause, wait, winner, arrived, cancel, outcome,
                   hostUses, owned>>

Step(w) == \/ Register(w) \/ Yield(w) \/ BeginCleanup(w)
           \/ RegisterCleanup(w) \/ ReleaseResource(w) \/ Finish(w)

Next ==
    \/ \E w \in Workers: Resume(w) \/ Step(w)
    \/ \E i \in BodyWaits, source \in Sources: HostEvent(i, source)
    \/ \E i \in BodyWaits: HostStop(i)
    \/ RequestCancel
    \/ ReleaseFrame
    \/ UNCHANGED vars

Spec == Init /\ [][Next]_vars

\* Fairness is an extra assumption for progress, not for safety. It does not
\* assume that a socket becomes ready or that a timer expires.
FairSpec == /\ Spec
            /\ WF_vars(\E w \in Workers: Resume(w))
            /\ WF_vars(\E w \in Workers: Step(w))
            /\ \A i \in BodyWaits: WF_vars(HostStop(i))
            /\ WF_vars(ReleaseFrame)

TypeOK ==
    /\ queued \in BOOLEAN
    /\ runners \subseteq Workers
    /\ mode \in {"Body", "Cleanup", "Finished"}
    /\ pause \in {"None", "Registered", "Waiting"}
    /\ wait \in {0} \cup Waits
    /\ winner \in [Waits -> Sources \cup {"unused", "pending", "cancel", "stopped"}]
    /\ arrived \subseteq (BodyWaits \X Sources)
    /\ cancel \in BOOLEAN
    /\ outcome \in {"none", "Returned", "Cancelled"}
    /\ hostUses \subseteq BodyWaits
    /\ owned \in {SubSeq(Owners, 1, n): n \in 0..Len(Owners)}
    /\ frame \in {"Live", "Released"}

OneWorkerPerTask == Cardinality(runners) <= 1
QueuedOnlyWhenParked == queued => runners = {}
PauseReleasesWorker == pause = "Waiting" => runners = {}
NoLostWake == pause = "Waiting" /\ winner[wait] # "pending" => queued
WakeHasCause == pause = "Waiting" /\ queued => winner[wait] # "pending"
CancelledOnlyOnRequest == outcome = "Cancelled" => cancel
HostKeepsOwners == hostUses # {} => owned = Owners /\ frame = "Live"
FinishAfterCleanup ==
    mode = "Finished" => /\ owned = <<>> /\ hostUses = {}
                         /\ runners = {} /\ ~queued
ReleaseAfterCompletion == frame = "Released" => mode = "Finished"

OneEventWins ==
    [][\A i \in Waits:
        winner[i] \notin {"unused", "pending"} => winner'[i] = winner[i]]_vars
ReleaseInReverseOnce ==
    [][owned' # owned => /\ mode = "Cleanup"
                         /\ owned = Append(owned', owned[Len(owned)])]_vars

CompletedWaitResumes ==
    (pause = "Waiting" /\ winner[wait] # "pending") ~> (runners # {})
CancelledTaskIsReleased == cancel ~> (frame = "Released")
=============================================================================
