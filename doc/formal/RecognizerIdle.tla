--------------------------- MODULE RecognizerIdle ---------------------------
(***************************************************************************)
(* The recognizer service exiting when idle, against D-Bus activation.    *)
(*                                                                         *)
(* Clients call the well-known name org.inktex.Recognizer. The bus routes *)
(* a call to the current owner, or, when there is none, holds it and      *)
(* starts a new instance (activation). Each instance receives messages    *)
(* from one ordered stream (its socket), dispatches each call to a        *)
(* handler, and replies when the handler finishes.                        *)
(*                                                                         *)
(* Old protocol (Fixed = FALSE): when no handler runs, exit; the bus      *)
(* drops the name. Calls already routed to the instance but not yet       *)
(* handled are lost.                                                       *)
(*                                                                         *)
(* New protocol (Fixed = TRUE): when no handler runs, release the name.   *)
(* The bus answers ReleaseName on the same ordered stream as the calls it *)
(* routed before the release, so once the reply is received every call    *)
(* that will ever reach this instance has been received. Exit when, after *)
(* that, no handler runs and none is about to start.                      *)
(*                                                                         *)
(* The bus hands calls it held during activation to the new owner in the *)
(* same step that grants the name (dbus-daemon sends them from its        *)
(* RequestName handling), so they precede anything the owner does after   *)
(* acquiring the name. Start models that.                                  *)
(*                                                                         *)
(* "About to start" (pending) is not observable in the implementation: a  *)
(* call read from the socket starts its handler after a short dispatch    *)
(* delay. The implementation waits a grace period with no handler start;  *)
(* modelling that as "pending = {}" assumes the dispatch delay is shorter *)
(* than the grace period.                                                  *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS Clients,  \* model values
          MaxInst,  \* instances the bus may start (bounds the model)
          Fixed     \* TRUE: new protocol; FALSE: old protocol

Inst == 1..MaxInst
Released == "released"  \* the ReleaseName reply in an instance's stream

VARIABLES owner,     \* instance owning the name, 0 for none
          spawned,   \* instances started so far
          state,     \* per instance: off, starting, serving, releasing,
                     \*   draining, exited
          inbox,     \* per instance: ordered stream of calls (client ids)
                     \*   and the Released marker
          pending,   \* per instance: calls read, handler not yet started
          busy,      \* per instance: calls whose handler runs
          held,      \* calls the bus holds while activating
          client     \* per client: idle, waiting, ok, failed

vars == <<owner, spawned, state, inbox, pending, busy, held, client>>

TypeOK ==
    /\ owner \in 0..MaxInst
    /\ spawned \in 0..MaxInst
    /\ state \in [Inst -> {"off", "starting", "serving", "releasing",
                           "draining", "exited"}]
    /\ \A i \in Inst : \A k \in 1..Len(inbox[i]) :
            inbox[i][k] \in Clients \cup {Released}
    /\ pending \in [Inst -> SUBSET Clients]
    /\ busy \in [Inst -> SUBSET Clients]
    /\ held \subseteq Clients
    /\ client \in [Clients -> {"idle", "waiting", "ok", "failed"}]

Init ==
    /\ owner = 0
    /\ spawned = 0
    /\ state = [i \in Inst |-> "off"]
    /\ inbox = [i \in Inst |-> <<>>]
    /\ pending = [i \in Inst |-> {}]
    /\ busy = [i \in Inst |-> {}]
    /\ held = {}
    /\ client = [c \in Clients |-> "idle"]

Activating == \E i \in Inst : state[i] = "starting"

\* A client calls Recognize on the well-known name.
Call(c) ==
    /\ client[c] = "idle"
    /\ client' = [client EXCEPT ![c] = "waiting"]
    /\ IF owner # 0
         THEN /\ inbox' = [inbox EXCEPT ![owner] = Append(@, c)]
              /\ UNCHANGED <<held, spawned, state>>
         ELSE /\ held' = held \cup {c}
              /\ IF Activating
                   THEN UNCHANGED <<spawned, state>>
                   ELSE /\ spawned < MaxInst
                        /\ spawned' = spawned + 1
                        /\ state' = [state EXCEPT ![spawned + 1] = "starting"]
              /\ UNCHANGED inbox
    /\ UNCHANGED <<owner, pending, busy>>

\* The calls of a set, in some order.
SeqOf(S) == CHOOSE f \in [1..Cardinality(S) -> S] : \A j, k \in DOMAIN f :
                j # k => f[j] # f[k]

\* A started instance takes the name, and with it the held calls.
Start(i) ==
    /\ state[i] = "starting"
    /\ owner = 0
    /\ owner' = i
    /\ state' = [state EXCEPT ![i] = "serving"]
    /\ inbox' = [inbox EXCEPT ![i] = @ \o SeqOf(held)]
    /\ held' = {}
    /\ UNCHANGED <<spawned, pending, busy, client>>

\* The instance reads the next message from its stream.
Receive(i) ==
    /\ state[i] \in {"serving", "releasing", "draining"}
    /\ inbox[i] # <<>>
    /\ LET m == Head(inbox[i]) IN
         IF m = Released
           THEN /\ state' = [state EXCEPT ![i] = "draining"]
                /\ UNCHANGED pending
           ELSE /\ pending' = [pending EXCEPT ![i] = @ \cup {m}]
                /\ UNCHANGED state
    /\ inbox' = [inbox EXCEPT ![i] = Tail(@)]
    /\ UNCHANGED <<owner, spawned, busy, held, client>>

Begin(i, c) ==
    /\ c \in pending[i]
    /\ pending' = [pending EXCEPT ![i] = @ \ {c}]
    /\ busy' = [busy EXCEPT ![i] = @ \cup {c}]
    /\ UNCHANGED <<owner, spawned, state, inbox, held, client>>

Finish(i, c) ==
    /\ c \in busy[i]
    /\ busy' = [busy EXCEPT ![i] = @ \ {c}]
    /\ client' = [client EXCEPT ![c] = "ok"]
    /\ UNCHANGED <<owner, spawned, state, inbox, pending, held>>

\* A client that got its answer may call again.
Again(c) ==
    /\ client[c] = "ok"
    /\ client' = [client EXCEPT ![c] = "idle"]
    /\ UNCHANGED <<owner, spawned, state, inbox, pending, busy, held>>

\* Old protocol: no handler runs, so exit. Everything routed here is lost.
ExitOld(i) ==
    /\ ~Fixed
    /\ state[i] = "serving"
    /\ busy[i] = {}
    /\ state' = [state EXCEPT ![i] = "exited"]
    /\ owner' = IF owner = i THEN 0 ELSE owner
    /\ LET lost == pending[i] \cup {inbox[i][k] : k \in 1..Len(inbox[i])}
       IN client' = [c \in Clients |-> IF c \in lost THEN "failed"
                                                     ELSE client[c]]
    /\ inbox' = [inbox EXCEPT ![i] = <<>>]
    /\ pending' = [pending EXCEPT ![i] = {}]
    /\ UNCHANGED <<spawned, busy, held>>

\* New protocol, step 1: no handler runs, so release the name. The bus
\* stops routing here at once and queues its reply behind the calls it
\* already routed.
Release(i) ==
    /\ Fixed
    /\ state[i] = "serving"
    /\ owner = i
    /\ busy[i] = {}
    /\ owner' = 0
    /\ state' = [state EXCEPT ![i] = "releasing"]
    /\ inbox' = [inbox EXCEPT ![i] = Append(@, Released)]
    /\ UNCHANGED <<spawned, pending, busy, held, client>>

\* New protocol, step 2: after the reply, exit once nothing runs or waits.
Exit(i) ==
    /\ Fixed
    /\ state[i] = "draining"
    /\ inbox[i] = <<>>
    /\ pending[i] = {}
    /\ busy[i] = {}
    /\ state' = [state EXCEPT ![i] = "exited"]
    /\ UNCHANGED <<owner, spawned, inbox, pending, busy, held, client>>

Next ==
    \/ \E c \in Clients : Call(c) \/ Again(c)
    \/ \E i \in Inst : Start(i) \/ Receive(i) \/ ExitOld(i)
                      \/ Release(i) \/ Exit(i)
    \/ \E i \in Inst, c \in Clients : Begin(i, c) \/ Finish(i, c)

\* The service and the bus make progress; clients need not call.
Fairness ==
    /\ \A i \in Inst : WF_vars(Start(i)) /\ WF_vars(Receive(i))
                       /\ WF_vars(Exit(i))
    /\ \A i \in Inst, c \in Clients : WF_vars(Begin(i, c))
                                      /\ WF_vars(Finish(i, c))

Spec == Init /\ [][Next]_vars /\ Fairness

----------------------------------------------------------------------------
\* No call is ever lost.
NoLostCall == \A c \in Clients : client[c] # "failed"

\* At most one instance owns the name, and only a serving one.
OwnerServes == owner # 0 => state[owner] = "serving"

\* Every call is eventually answered (unless the model ran out of
\* instances, which only bounds the state space).
Answered == \A c \in Clients : client[c] = "waiting" ~> client[c] = "ok"
=============================================================================
