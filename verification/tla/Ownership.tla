----------------------------- MODULE Ownership -----------------------------
EXTENDS Naturals, FiniteSets

Owners == {"photo", "store"}
Readers == {"reader1", "reader2"}
NoOwner == "none"
NoWriter == "none"

VARIABLES owner, readers, writer, moved, alive, releaseCount, releasedBy
vars == <<owner, readers, writer, moved, alive, releaseCount, releasedBy>>

Init == /\ owner = "photo"
        /\ readers = {}
        /\ writer = NoWriter
        /\ moved = {}
        /\ alive = TRUE
        /\ releaseCount = 0
        /\ releasedBy = NoOwner

ReadBorrow(who, reader) ==
    /\ alive
    /\ owner = who
    /\ writer = NoWriter
    /\ reader \notin readers
    /\ readers' = readers \cup {reader}
    /\ UNCHANGED <<owner, writer, moved, alive, releaseCount, releasedBy>>

EndRead(reader) ==
    /\ reader \in readers
    /\ readers' = readers \ {reader}
    /\ UNCHANGED <<owner, writer, moved, alive, releaseCount, releasedBy>>

MutBorrow(who) ==
    /\ alive
    /\ owner = who
    /\ readers = {}
    /\ writer = NoWriter
    /\ writer' = "writer"
    /\ UNCHANGED <<owner, readers, moved, alive, releaseCount, releasedBy>>

EndMut ==
    /\ writer = "writer"
    /\ writer' = NoWriter
    /\ UNCHANGED <<owner, readers, moved, alive, releaseCount, releasedBy>>

Take(from, to) ==
    /\ alive
    /\ owner = from
    /\ from # to
    /\ to \notin moved
    /\ readers = {}
    /\ writer = NoWriter
    /\ owner' = to
    /\ moved' = moved \cup {from}
    /\ UNCHANGED <<readers, writer, alive, releaseCount, releasedBy>>

Release(who) ==
    /\ alive
    /\ owner = who
    /\ readers = {}
    /\ writer = NoWriter
    /\ owner' = NoOwner
    /\ alive' = FALSE
    /\ releaseCount' = releaseCount + 1
    /\ releasedBy' = who
    /\ UNCHANGED <<readers, writer, moved>>

Next ==
    \/ \E who \in Owners, reader \in Readers: ReadBorrow(who, reader)
    \/ \E reader \in Readers: EndRead(reader)
    \/ \E who \in Owners: MutBorrow(who)
    \/ EndMut
    \/ \E from \in Owners, to \in Owners: Take(from, to)
    \/ \E who \in Owners: Release(who)
    \/ UNCHANGED vars

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ owner \in Owners \cup {NoOwner}
    /\ readers \subseteq Readers
    /\ writer \in {NoWriter, "writer"}
    /\ moved \subseteq Owners
    /\ alive \in BOOLEAN
    /\ releaseCount \in 0..1
    /\ releasedBy \in Owners \cup {NoOwner}

UniqueOwner == alive <=> owner \in Owners
ExclusiveMut == writer # NoWriter => readers = {}
NoDanglingBorrow == (readers # {} \/ writer # NoWriter) => alive
NoUseAfterTake == owner \notin moved
ReleaseExactlyOnce == releaseCount = (IF alive THEN 0 ELSE 1)
CleanupFollowsOwner ==
    /\ (alive => releasedBy = NoOwner)
    /\ (~alive => releasedBy \in Owners \ moved)

\* Check the source state as well as the resulting state of each release.
ReleaseSafety ==
    [][(alive /\ ~alive') =>
        (readers = {} /\ writer = NoWriter /\ releasedBy' = owner)]_vars
TakeSafety ==
    [][(owner' # owner /\ owner' \in Owners) =>
        (readers = {} /\ writer = NoWriter /\ owner \in moved')]_vars
BorrowKeepsOwner ==
    [][(readers' # readers \/ writer' # writer) => owner' = owner]_vars
=============================================================================
