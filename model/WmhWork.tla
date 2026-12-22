------------------------------ MODULE WmhWork ------------------------------
(***************************************************************************)
(* WMH: Tasks, runs, reports, acceptance, parents and dependencies.        *)
(* It states the intended design of docs/detail.md (chapters 3, 4 and 9).  *)
(*                                                                         *)
(* One action is one command.  A command reads and writes in one database  *)
(* transaction, so there is no gap between a check and the write.          *)
(*                                                                         *)
(* Left out: who acts (WmhRights), goals (WmhGoals), the texts themselves, *)
(* failed and interrupted are one state "failed", a question or an outside *)
(* reason to wait is one flag, one artifact version per successful report, *)
(* one place to integrate into.                                            *)
(*                                                                         *)
(* Parts: which parts a setting looks at: "runs" (otherwise the way to    *)
(* review is one step), "edits", "waits", "integrated".                   *)
(* Weak: names of rules that are switched off on purpose.  With {} this is *)
(* the design; the other settings show that the model notices the loss.    *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS Tasks, NoTask, MaxRuns, MaxReps, MaxVer, Parts, Weak

VARIABLES
  st,       \* state of a task
  par,      \* parent
  deps,     \* set of <<consumer, producer, "done" | "integrated">>
  wait,     \* a reason that keeps the task from starting
  ver,      \* last fixed version, 0 = none yet
  dirty,    \* the draft differs from the last fixed version
  plan,     \* the definition names a place to integrate into
  rTask, rVer, rState, nextRun,   \* runs: task, task version used, state
  pRun, nextRep,                  \* reports of successful runs
  subj,     \* report under review (or accepted), 0 = none
  acc,      \* accepted report, 0 = none
  accVer,   \* task version the acceptance is bound to
  accOk,    \* the acceptor said "it also meets the current version"
  integ     \* reports whose artifact has been integrated

tv == <<st, par, deps, wait, ver, dirty, plan>>
rv == <<rTask, rVer, rState, nextRun>>
pv == <<pRun, nextRep, subj, acc, accVer, accOk, integ>>
vars == <<tv, rv, pv>>

Runs == 1..MaxRuns
Reps == 1..MaxReps
Open == {"draft", "ready", "in_progress", "in_review"}
Closed == {"done", "cancelled"}
On(rule) == rule \notin Weak

-----------------------------------------------------------------------------
RECURSIVE AncN(_, _)
AncN(t, n) == IF n = 0 \/ par[t] = NoTask THEN {} ELSE {par[t]} \cup AncN(par[t], n - 1)
Anc(t) == AncN(t, Cardinality(Tasks))
Kids(t) == {c \in Tasks : par[c] = t}

\* What a task waits for: its children (to be done) and its dependencies.
WaitsOn(t) == Kids(t) \cup {p \in Tasks : \E k \in {"done", "integrated"} : <<t, p, k>> \in deps}
RECURSIVE ReachN(_, _)
ReachN(S, n) == IF n = 0 THEN S ELSE ReachN(S \cup UNION {WaitsOn(x) : x \in S}, n - 1)
Reach(S) == ReachN(S, Cardinality(Tasks))

Running(t) == \E r \in Runs : rTask[r] = t /\ rState[r] = "running"
Met(d) == IF d[3] = "done" THEN st[d[2]] = "done" ELSE acc[d[2]] # 0 /\ acc[d[2]] \in integ
Meetable(p, k) == st[p] \notin {"absent", "cancelled"} /\ (k = "integrated" => plan[p])
ParentAllows(t) == IF par[t] = NoTask THEN TRUE ELSE st[par[t]] \in Open

-----------------------------------------------------------------------------
Init ==
  /\ st = [t \in Tasks |-> "absent"] /\ par = [t \in Tasks |-> NoTask] /\ deps = {}
  /\ wait = [t \in Tasks |-> FALSE] /\ ver = [t \in Tasks |-> 0]
  /\ dirty = [t \in Tasks |-> FALSE] /\ plan = [t \in Tasks |-> FALSE]
  /\ rTask = [r \in Runs |-> NoTask] /\ rVer = [r \in Runs |-> 0]
  /\ rState = [r \in Runs |-> "unused"] /\ nextRun = 1
  /\ pRun = [p \in Reps |-> 0] /\ nextRep = 1
  /\ subj = [t \in Tasks |-> 0] /\ acc = [t \in Tasks |-> 0]
  /\ accVer = [t \in Tasks |-> 0] /\ accOk = [t \in Tasks |-> FALSE] /\ integ = {}

Add(t, p, b) ==
  /\ st[t] = "absent" /\ p # t /\ (b => "integrated" \in Parts)
  /\ p # NoTask => st[p] \in Open
  /\ st' = [st EXCEPT ![t] = "draft"] /\ par' = [par EXCEPT ![t] = p]
  /\ plan' = [plan EXCEPT ![t] = b]
  /\ UNCHANGED <<deps, wait, ver, dirty, rv, pv>>

\* Definition edits.  A draft has no version of its own; later edits make one.
EditDraft(t, b) ==
  /\ "edits" \in Parts /\ (b => "integrated" \in Parts)
  /\ st[t] = "draft" /\ (b # plan[t] \/ (ver[t] > 0 /\ ~dirty[t]))
  /\ plan' = [plan EXCEPT ![t] = b] /\ dirty' = [dirty EXCEPT ![t] = TRUE]
  /\ UNCHANGED <<st, par, deps, wait, ver, rv, pv>>

EditDef(t, b) ==
  /\ "edits" \in Parts /\ (b => "integrated" \in Parts)
  /\ st[t] \in {"ready", "in_progress", "in_review"} \cup (IF On("done-is-frozen") THEN {} ELSE {"done"})
  /\ ver[t] < MaxVer
  /\ ver' = [ver EXCEPT ![t] = @ + 1] /\ plan' = [plan EXCEPT ![t] = b]
  /\ UNCHANGED <<st, par, deps, wait, dirty, rv, pv>>

Ready(t) ==
  LET v == IF ver[t] = 0 \/ dirty[t] THEN ver[t] + 1 ELSE ver[t] IN
  /\ st[t] = "draft" /\ v <= MaxVer
  /\ st' = [st EXCEPT ![t] = "ready"] /\ ver' = [ver EXCEPT ![t] = v]
  /\ dirty' = [dirty EXCEPT ![t] = FALSE]
  /\ UNCHANGED <<par, deps, wait, plan, rv, pv>>

Take(t) ==
  /\ st[t] = "ready" /\ st' = [st EXCEPT ![t] = "in_progress"]
  /\ UNCHANGED <<par, deps, wait, ver, dirty, plan, rv, pv>>

Release(t) ==
  /\ st[t] = "in_progress" /\ ~Running(t) /\ st' = [st EXCEPT ![t] = "ready"]
  /\ UNCHANGED <<par, deps, wait, ver, dirty, plan, rv, pv>>

SetWait(t, b) ==
  /\ "waits" \in Parts /\ st[t] \in Open /\ wait[t] # b /\ wait' = [wait EXCEPT ![t] = b]
  /\ UNCHANGED <<st, par, deps, ver, dirty, plan, rv, pv>>

-----------------------------------------------------------------------------
Start(t) ==
  /\ "runs" \in Parts /\ st[t] = "in_progress" /\ nextRun <= MaxRuns
  /\ On("one-run") => ~Running(t)
  /\ ~wait[t] /\ \A d \in deps : d[1] = t => Met(d)
  /\ rTask' = [rTask EXCEPT ![nextRun] = t] /\ rVer' = [rVer EXCEPT ![nextRun] = ver[t]]
  /\ rState' = [rState EXCEPT ![nextRun] = "running"] /\ nextRun' = nextRun + 1
  /\ UNCHANGED <<tv, pv>>

\* Without "runs": start, success and report in one step, always report 1.
JustReport(t) ==
  /\ "runs" \notin Parts /\ st[t] = "in_progress"
  /\ ~wait[t] /\ \A d \in deps : d[1] = t => Met(d)
  /\ st' = [st EXCEPT ![t] = "in_review"] /\ subj' = [subj EXCEPT ![t] = 1]
  /\ UNCHANGED <<par, deps, wait, ver, dirty, plan, rv, pRun, nextRep, acc, accVer, accOk, integ>>

\* The end of a run, on time (running) or late (unknown).  Only a success can
\* move the task to review, and only when nothing else is running.
Finish(r, res) ==
  LET t == rTask[r]
      toReview == res = "succeeded" /\ st[t] = "in_progress"
                  /\ ~\E q \in Runs : q # r /\ rTask[q] = t /\ rState[q] = "running" IN
  /\ rState[r] \in {"running", "unknown"}
  /\ rState' = [rState EXCEPT ![r] = res]
  /\ IF res = "succeeded"
     THEN /\ nextRep <= MaxReps
          /\ pRun' = [pRun EXCEPT ![nextRep] = r] /\ nextRep' = nextRep + 1
          /\ subj' = IF toReview THEN [subj EXCEPT ![t] = nextRep] ELSE subj
     ELSE UNCHANGED <<pRun, nextRep, subj>>
  /\ st' = IF toReview THEN [st EXCEPT ![t] = "in_review"] ELSE st
  /\ UNCHANGED <<par, deps, wait, ver, dirty, plan, rTask, rVer, nextRun, acc, accVer, accOk, integ>>

Settle(r) ==
  /\ rState[r] = "running" /\ rState' = [rState EXCEPT ![r] = "unknown"]
  /\ UNCHANGED <<tv, rTask, rVer, nextRun, pv>>

\* A corrected report replaces the one under review.
CorrectReport(t) ==
  /\ "runs" \in Parts /\ st[t] = "in_review" /\ nextRep <= MaxReps
  /\ pRun' = [pRun EXCEPT ![nextRep] = pRun[subj[t]]] /\ nextRep' = nextRep + 1
  /\ subj' = [subj EXCEPT ![t] = nextRep]
  /\ UNCHANGED <<tv, rv, acc, accVer, accOk, integ>>

-----------------------------------------------------------------------------
Accept(t, m) ==
  LET old == "runs" \in Parts /\ rVer[pRun[subj[t]]] # ver[t] IN
  /\ st[t] = "in_review" /\ subj[t] # 0
  /\ On("children-first") => \A c \in Kids(t) : st[c] = "done"
  /\ On("version-check") => (old = m)          \* an old report needs the statement
  /\ st' = [st EXCEPT ![t] = "done"] /\ acc' = [acc EXCEPT ![t] = subj[t]]
  /\ accVer' = [accVer EXCEPT ![t] = ver[t]] /\ accOk' = [accOk EXCEPT ![t] = m]
  /\ UNCHANGED <<par, deps, wait, ver, dirty, plan, rv, pRun, nextRep, subj, integ>>

Return(t) ==
  /\ st[t] = "in_review" /\ st' = [st EXCEPT ![t] = "in_progress"] /\ subj' = [subj EXCEPT ![t] = 0]
  /\ UNCHANGED <<par, deps, wait, ver, dirty, plan, rv, pRun, nextRep, acc, accVer, accOk, integ>>

\* to = "in_progress": the acceptance is corrected and the task goes on.
\* to = "in_review": an acceptance recorded for a person is taken back.
Unaccept(t, to) ==
  /\ st[t] = "done" /\ (On("closed-parent") => ParentAllows(t))
  /\ st' = [st EXCEPT ![t] = to] /\ acc' = [acc EXCEPT ![t] = 0]
  /\ accVer' = [accVer EXCEPT ![t] = 0] /\ accOk' = [accOk EXCEPT ![t] = FALSE]
  /\ subj' = IF to = "in_progress" THEN [subj EXCEPT ![t] = 0] ELSE subj
  /\ UNCHANGED <<par, deps, wait, ver, dirty, plan, rv, pRun, nextRep, integ>>

Integrate(p) ==
  /\ p < nextRep /\ p \notin integ /\ integ' = integ \cup {p}
  /\ UNCHANGED <<tv, rv, pRun, nextRep, subj, acc, accVer, accOk>>

-----------------------------------------------------------------------------
\* Cancelling takes the open tasks below along, except those in keep.  A kept
\* task whose parent is cancelled becomes independent.  Runs still going in
\* the cancelled tasks become unknown in the same command.
Cancel(t, keep) ==
  LET below == {d \in Tasks : t \in Anc(d) /\ st[d] \in Open}
      gone == {t} \cup (below \ keep) IN
  /\ st[t] \in Open /\ keep \subseteq below
  /\ st' = [x \in Tasks |-> IF x \in gone THEN "cancelled" ELSE st[x]]
  /\ par' = IF On("detach-kept")
            THEN [x \in Tasks |-> IF x \in keep /\ par[x] \in gone THEN NoTask ELSE par[x]] ELSE par
  /\ rState' = [r \in Runs |-> IF On("end-runs") /\ rState[r] = "running" /\ rTask[r] \in gone
                               THEN "unknown" ELSE rState[r]]
  /\ subj' = [x \in Tasks |-> IF x \in gone THEN 0 ELSE subj[x]]
  /\ UNCHANGED <<deps, wait, ver, dirty, plan, rTask, rVer, nextRun, pRun, nextRep, acc, accVer, accOk, integ>>

Reopen(t, detach) ==
  /\ st[t] = "cancelled" /\ (detach => par[t] # NoTask)
  /\ (~detach /\ On("closed-parent")) => ParentAllows(t)
  /\ st' = [st EXCEPT ![t] = "draft"]
  /\ par' = IF detach THEN [par EXCEPT ![t] = NoTask] ELSE par
  /\ UNCHANGED <<deps, wait, ver, dirty, plan, rv, pv>>

Attach(t, p) ==
  /\ par[t] = NoTask /\ st[t] \notin {"absent", "cancelled"} /\ st[p] \in Open
  /\ t # p /\ (On("cycle-check") => p \notin Reach({t}))
  /\ par' = [par EXCEPT ![t] = p]
  /\ UNCHANGED <<st, deps, wait, ver, dirty, plan, rv, pv>>

Detach(t) ==
  /\ par[t] # NoTask /\ st[par[t]] # "done"
  /\ par' = [par EXCEPT ![t] = NoTask]
  /\ UNCHANGED <<st, deps, wait, ver, dirty, plan, rv, pv>>

Depend(c, p, k) ==
  /\ k = "integrated" => "integrated" \in Parts
  /\ st[c] \in Open /\ c # p /\ \A j \in {"done", "integrated"} : <<c, p, j>> \notin deps
  /\ On("meetable") => Meetable(p, k)
  /\ st[p] # "absent"
  /\ On("cycle-check") => c \notin Reach({p})
  /\ deps' = deps \cup {<<c, p, k>>}
  /\ UNCHANGED <<st, par, wait, ver, dirty, plan, rv, pv>>

Undepend(d) ==
  /\ d \in deps /\ st[d[1]] \in Open /\ deps' = deps \ {d}
  /\ UNCHANGED <<st, par, wait, ver, dirty, plan, rv, pv>>

-----------------------------------------------------------------------------
Next ==
  \/ \E t \in Tasks, p \in Tasks \cup {NoTask}, b \in BOOLEAN : Add(t, p, b)
  \/ \E t \in Tasks, b \in BOOLEAN : EditDraft(t, b) \/ EditDef(t, b) \/ SetWait(t, b) \/ Accept(t, b) \/ Reopen(t, b)
  \/ \E t \in Tasks : Ready(t) \/ Take(t) \/ Release(t) \/ Start(t) \/ JustReport(t) \/ CorrectReport(t) \/ Return(t) \/ Detach(t)
  \/ \E t \in Tasks, to \in {"in_progress", "in_review"} : Unaccept(t, to)
  \/ \E r \in Runs, res \in {"succeeded", "failed"} : Finish(r, res)
  \/ \E r \in Runs : Settle(r)
  \/ \E p \in Reps : Integrate(p)
  \/ \E t \in Tasks, keep \in SUBSET Tasks : Cancel(t, keep)
  \/ \E t \in Tasks, p \in Tasks : Attach(t, p)
  \/ \E c \in Tasks, p \in Tasks, k \in {"done", "integrated"} : Depend(c, p, k)
  \/ \E d \in deps : Undepend(d)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
TypeOK ==
  /\ st \in [Tasks -> Open \cup Closed \cup {"absent"}] /\ par \in [Tasks -> Tasks \cup {NoTask}]
  /\ deps \subseteq Tasks \X Tasks \X {"done", "integrated"}
  /\ wait \in [Tasks -> BOOLEAN] /\ ver \in [Tasks -> 0..MaxVer] /\ dirty \in [Tasks -> BOOLEAN]
  /\ plan \in [Tasks -> BOOLEAN]
  /\ rTask \in [Runs -> Tasks \cup {NoTask}] /\ rVer \in [Runs -> 0..MaxVer]
  /\ rState \in [Runs -> {"unused", "running", "succeeded", "failed", "unknown"}] /\ nextRun \in 1..(MaxRuns + 1)
  /\ pRun \in [Reps -> 0..MaxRuns] /\ nextRep \in 1..(MaxReps + 1)
  /\ subj \in [Tasks -> 0..MaxReps] /\ acc \in [Tasks -> 0..MaxReps]
  /\ accVer \in [Tasks -> 0..MaxVer] /\ accOk \in [Tasks -> BOOLEAN] /\ integ \subseteq Reps

\* WMH-1: a done task is accepted for its current version, by a report of a
\* successful run of the same task, made on that version or stated to meet it.
WMH1_AcceptanceIsBound ==
  \A t \in Tasks : st[t] = "done" =>
     /\ acc[t] # 0 /\ accVer[t] = ver[t]
     /\ rTask[pRun[acc[t]]] = t /\ rState[pRun[acc[t]]] = "succeeded"
     /\ rVer[pRun[acc[t]]] = ver[t] \/ accOk[t]

WMH2_RunningOnlyInProgress == \A r \in Runs : rState[r] = "running" => st[rTask[r]] = "in_progress"
WMH3_DoneIffAccepted == \A t \in Tasks : (st[t] = "done") <=> (acc[t] # 0)
WMH4_DoneParentHasDoneChildren == \A c \in Tasks : (par[c] # NoTask /\ st[par[c]] = "done") => st[c] = "done"
WMH5_NoCycle == \A t \in Tasks : t \notin Reach(WaitsOn(t))
WMH19_OneRunAtATime == \A t \in Tasks : Cardinality({r \in Runs : rTask[r] = t /\ rState[r] = "running"}) <= 1
WMH20_CancelledParentHasNoOpenChild ==
  \A c \in Tasks : (par[c] # NoTask /\ st[par[c]] = "cancelled") => st[c] \notin Open
ReviewHasAReport ==
  \A t \in Tasks : st[t] = "in_review" => subj[t] # 0 /\ rTask[pRun[subj[t]]] = t /\ rState[pRun[subj[t]]] = "succeeded"

WMH15_StartWhenReady ==
  [][\A r \in Runs : (rState[r] = "unused" /\ rState'[r] = "running") =>
        LET t == rTask'[r] IN st[t] = "in_progress" /\ ~wait[t] /\ \A d \in deps : d[1] = t => Met(d)]_vars
WMH16_NewDependencyCanBeMet == [][\A d \in deps' \ deps : Meetable(d[2], d[3])]_vars

Moves == {<<"absent", "draft">>, <<"draft", "ready">>, <<"ready", "in_progress">>, <<"in_progress", "ready">>,
          <<"in_progress", "in_review">>, <<"in_review", "done">>, <<"in_review", "in_progress">>,
          <<"done", "in_progress">>, <<"done", "in_review">>, <<"cancelled", "draft">>}
         \cup {<<s, "cancelled">> : s \in Open}
WMH18_OnlyListedMoves == [][\A t \in Tasks : st'[t] # st[t] => <<st[t], st'[t]>> \in Moves]_vars

\* Any open task can be cancelled at once, whatever is running below it.
NothingIsStuck == \A t \in Tasks : st[t] \in Open => ENABLED Cancel(t, {})

-----------------------------------------------------------------------------
(* These say that something never happens.  They must be violated: otherwise *)
(* the properties above would hold only because nothing can be reached.      *)
Never_DoneChain ==
  ~\E a, b, c \in Tasks : par[b] = a /\ par[c] = b /\ st[a] = "done" /\ st[b] = "done" /\ st[c] = "done"
Never_OldReportAccepted == \A t \in Tasks : ~(st[t] = "done" /\ accOk[t])
Never_LateReportReviewed ==
  [][~\E r \in Runs : rState[r] = "unknown" /\ rState'[r] = "succeeded" /\ st' # st]_vars
Never_StartAfterIntegration ==
  ~\E d \in deps : d[3] = "integrated" /\ Met(d) /\ st[d[1]] = "in_review"
Never_KeptChildLivesOn ==
  [][~\E a, c \in Tasks : par[c] = a /\ st[a] \in Open /\ st'[a] = "cancelled" /\ st'[c] = "in_progress"]_vars

\* The names of the tasks do not matter (TLC looks at fewer states).
Sym == Permutations(Tasks)
=============================================================================
