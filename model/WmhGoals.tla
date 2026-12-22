------------------------------ MODULE WmhGoals -----------------------------
(***************************************************************************)
(* WMH: Goals with several parents, criteria, assessments and achievement. *)
(* It states the intended design of docs/detail.md (chapters 3, 4 and 9).  *)
(*                                                                         *)
(* A criterion keeps its id over the versions of the goal; its content has *)
(* a revision.  An assessment is bound to that revision, to the reports    *)
(* used as evidence, and to the achievement of each required child goal.   *)
(*                                                                         *)
(* Left out: who acts (WmhRights), tasks (WmhWork; no goal command changes *)
(* a task and no task command changes a goal), the texts themselves.       *)
(*                                                                         *)
(* Weak: names of rules that are switched off on purpose ({} = design).    *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS Goals, Crits, Reports, MaxRev, MaxVer, MaxAch, Weak

VARIABLES
  gs,     \* state of a goal
  gv,     \* version, 0 = never active
  on,     \* criterion slot is used in the current definition
  crev,   \* revision of the criterion's content (never reused)
  req,    \* goals that the criterion requires
  ares,   \* result of the last assessment ("unknown" also stands for "not met")
  arev,   \* revision it was made for
  aev,    \* reports used as evidence
  akid,   \* for each required goal, which achievement was seen
  bad,    \* reports whose acceptance was taken back, or whose text is lost
  nach    \* how many times a goal has been achieved so far

defv == <<gv, on, crev, req>>
asv == <<ares, arev, aev, akid>>
vars == <<gs, defv, asv, bad, nach>>
On(rule) == rule \notin Weak
Present == Goals \X Crits

-----------------------------------------------------------------------------
Needs(g) == UNION {req[g][c] : c \in {d \in Crits : on[g][d]}}
RECURSIVE ReachN(_, _)
ReachN(S, n) == IF n = 0 THEN S ELSE ReachN(S \cup UNION {Needs(x) : x \in S}, n - 1)
Reach(S) == ReachN(S, Cardinality(Goals))

\* The assessment still stands: same content, evidence not taken back, and the
\* required goals are still in the achievement that the assessor saw.
Stands(g, c) ==
  /\ ares[g][c] = "met" /\ arev[g][c] = crev[g][c]
  /\ aev[g][c] \cap bad = {}
  /\ \A h \in req[g][c] : gs[h] = "achieved" /\ (On("same-achievement") => akid[g][c][h] = nach[h])

Init ==
  /\ gs = [g \in Goals |-> "absent"] /\ gv = [g \in Goals |-> 0]
  /\ on = [g \in Goals |-> [c \in Crits |-> FALSE]] /\ crev = [g \in Goals |-> [c \in Crits |-> 0]]
  /\ req = [g \in Goals |-> [c \in Crits |-> {}]]
  /\ ares = [g \in Goals |-> [c \in Crits |-> "unknown"]] /\ arev = [g \in Goals |-> [c \in Crits |-> 0]]
  /\ aev = [g \in Goals |-> [c \in Crits |-> {}]]
  /\ akid = [g \in Goals |-> [c \in Crits |-> [h \in Goals |-> 0]]]
  /\ bad = {} /\ nach = [g \in Goals |-> 0]

Add(g) == gs[g] = "absent" /\ gs' = [gs EXCEPT ![g] = "candidate"] /\ UNCHANGED <<defv, asv, bad, nach>>

\* An edit of an active goal makes a new version, and the content of the
\* criterion a new revision.  A candidate has neither.
Editable(g) == gs[g] = "candidate" \/ (gs[g] = "active" /\ gv[g] < MaxVer)
NewRev(g, c) == IF gs[g] = "active" THEN crev[g][c] + 1 ELSE IF crev[g][c] = 0 THEN 1 ELSE crev[g][c]
Bump(g) == gv' = IF gs[g] = "active" THEN [gv EXCEPT ![g] = @ + 1] ELSE gv

\* Add a criterion, or change its content.
EditCriterion(g, c) ==
  /\ Editable(g) /\ NewRev(g, c) <= MaxRev /\ (~on[g][c] \/ gs[g] = "active")
  /\ on' = [on EXCEPT ![g][c] = TRUE] /\ crev' = [crev EXCEPT ![g][c] = NewRev(g, c)]
  /\ req' = IF on[g][c] THEN req ELSE [req EXCEPT ![g][c] = {}]
  /\ Bump(g) /\ UNCHANGED <<gs, asv, bad, nach>>

DropCriterion(g, c) ==
  /\ Editable(g) /\ on[g][c] /\ (gs[g] = "active" => \E d \in Crits \ {c} : on[g][d])
  /\ on' = [on EXCEPT ![g][c] = FALSE]
  /\ Bump(g) /\ UNCHANGED <<gs, crev, req, asv, bad, nach>>

\* The set of required goals is part of the criterion's content.
Require(g, c, h) ==
  /\ Editable(g) /\ on[g][c] /\ h \notin req[g][c] /\ NewRev(g, c) <= MaxRev
  /\ gs[h] \notin {"absent", "abandoned"} /\ h # g
  /\ On("cycle-check") => g \notin Reach({h})
  /\ req' = [req EXCEPT ![g][c] = @ \cup {h}] /\ crev' = [crev EXCEPT ![g][c] = NewRev(g, c)]
  /\ Bump(g) /\ UNCHANGED <<gs, on, asv, bad, nach>>

Unrequire(g, c, h) ==
  /\ Editable(g) /\ on[g][c] /\ h \in req[g][c] /\ NewRev(g, c) <= MaxRev
  /\ req' = [req EXCEPT ![g][c] = @ \ {h}] /\ crev' = [crev EXCEPT ![g][c] = NewRev(g, c)]
  /\ Bump(g) /\ UNCHANGED <<gs, on, asv, bad, nach>>

Start(g) ==
  /\ gs[g] = "candidate" /\ \E c \in Crits : on[g][c]
  /\ gs' = [gs EXCEPT ![g] = "active"] /\ gv' = [gv EXCEPT ![g] = 1]
  /\ UNCHANGED <<on, crev, req, asv, bad, nach>>

Assess(g, c, res, ev) ==
  /\ gs[g] = "active" /\ on[g][c]
  /\ res = "met" => /\ ev \cap bad = {} /\ (ev # {} \/ req[g][c] # {})
                    /\ \A h \in req[g][c] : gs[h] = "achieved"
  /\ res # "met" => ev = {}
  /\ ares' = [ares EXCEPT ![g][c] = res] /\ arev' = [arev EXCEPT ![g][c] = crev[g][c]]
  /\ aev' = [aev EXCEPT ![g][c] = ev]
  /\ akid' = [akid EXCEPT ![g][c] = [h \in Goals |-> IF res = "met" /\ h \in req[g][c] THEN nach[h] ELSE 0]]
  /\ UNCHANGED <<gs, defv, bad, nach>>

Achieve(g) ==
  /\ gs[g] = "active" /\ nach[g] < MaxAch
  /\ \E c \in Crits : on[g][c]
  /\ On("all-criteria") => \A c \in Crits : on[g][c] => Stands(g, c)
  /\ gs' = [gs EXCEPT ![g] = "achieved"] /\ nach' = [nach EXCEPT ![g] = @ + 1]
  /\ UNCHANGED <<defv, asv, bad>>

Abandon(g) ==
  /\ gs[g] \in {"candidate", "active"} /\ gs' = [gs EXCEPT ![g] = "abandoned"]
  /\ UNCHANGED <<defv, asv, bad, nach>>

Reopen(g) ==
  /\ gs[g] \in {"achieved", "abandoned"}
  /\ gs' = [gs EXCEPT ![g] = IF gv[g] = 0 THEN "candidate" ELSE "active"]
  /\ UNCHANGED <<defv, asv, bad, nach>>

\* On the task side: an acceptance is taken back, or a text is erased.
TakeBack(r) == r \notin bad /\ bad' = bad \cup {r} /\ UNCHANGED <<gs, defv, asv, nach>>

Next ==
  \/ \E g \in Goals : Add(g) \/ Start(g) \/ Achieve(g) \/ Abandon(g) \/ Reopen(g)
  \/ \E g \in Goals, c \in Crits : EditCriterion(g, c) \/ DropCriterion(g, c)
  \/ \E g \in Goals, c \in Crits, h \in Goals : Require(g, c, h) \/ Unrequire(g, c, h)
  \/ \E g \in Goals, c \in Crits, res \in {"met", "unknown"}, ev \in SUBSET Reports : (res = "unknown" => ares[g][c] = "met") /\ Assess(g, c, res, ev)
  \/ \E r \in Reports : TakeBack(r)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
TypeOK ==
  /\ gs \in [Goals -> {"absent", "candidate", "active", "achieved", "abandoned"}] /\ gv \in [Goals -> 0..MaxVer]
  /\ on \in [Goals -> [Crits -> BOOLEAN]] /\ crev \in [Goals -> [Crits -> 0..MaxRev]]
  /\ req \in [Goals -> [Crits -> SUBSET Goals]] /\ ares \in [Goals -> [Crits -> {"met", "unmet", "unknown"}]]
  /\ arev \in [Goals -> [Crits -> 0..MaxRev]] /\ aev \in [Goals -> [Crits -> SUBSET Reports]]
  /\ akid \in [Goals -> [Crits -> [Goals -> 0..MaxAch]]] /\ bad \subseteq Reports /\ nach \in [Goals -> 0..MaxAch]

WMH5_NoGoalCycle == \A g \in Goals : g \notin Reach(Needs(g))

\* WMH-6: at the moment of achieving, every criterion of the current version is
\* assessed "met" for its present content, with evidence that still stands, and
\* the required goals are in the very achievement the assessor looked at.
WMH6_AchievedOnFullEvidence ==
  [][\A g \in Goals : (gs[g] # "achieved" /\ gs'[g] = "achieved") =>
        /\ \E c \in Crits : on[g][c]
        /\ \A c \in Crits : on[g][c] =>
             /\ ares[g][c] = "met" /\ arev[g][c] = crev[g][c] /\ aev[g][c] \cap bad = {}
             /\ aev[g][c] # {} \/ req[g][c] # {}
             /\ \A h \in req[g][c] : gs[h] = "achieved" /\ akid[g][c][h] = nach[h]]_vars

\* WMH-7: one command moves at most one goal, and taking evidence back moves none.
WMH7_GoalsMoveAlone ==
  [][/\ Cardinality({g \in Goals : gs'[g] # gs[g]}) <= 1
     /\ bad' # bad => gs' = gs]_vars

Moves == {<<"absent", "candidate">>, <<"candidate", "active">>, <<"active", "achieved">>, <<"candidate", "abandoned">>,
          <<"active", "abandoned">>, <<"achieved", "active">>, <<"abandoned", "active">>, <<"abandoned", "candidate">>}
WMH18_OnlyListedMoves == [][\A g \in Goals : gs'[g] # gs[g] => <<gs[g], gs'[g]>> \in Moves]_vars
ActiveHasVersionAndCriterion ==
  \A g \in Goals : gs[g] \in {"active", "achieved"} => gv[g] > 0 /\ \E c \in Crits : on[g][c]

-----------------------------------------------------------------------------
(* Known not to hold, on purpose: an achieved goal does not change when its *)
(* evidence falls later.  That is why "needs another look" is shown.        *)
F1_AchievedStaysJustified ==
  \A g \in Goals : gs[g] = "achieved" => \A c \in Crits : on[g][c] => Stands(g, c)

-----------------------------------------------------------------------------
(* These say that something never happens.  They must be violated: otherwise *)
(* the properties above would hold only because nothing can be reached.      *)
Never_AchievedChain ==
  ~\E a, b, c \in Goals : b \in Needs(a) /\ c \in Needs(b)
                            /\ gs[a] = "achieved" /\ gs[b] = "achieved" /\ gs[c] = "achieved"
Never_SharedChild ==
  ~\E a, b, c \in Goals : a # b /\ c \in Needs(a) /\ c \in Needs(b) /\ gs[a] = "achieved" /\ gs[b] = "abandoned"

\* The names of the goals, criteria and reports do not matter (TLC looks at fewer states).
Sym == Permutations(Goals) \cup Permutations(Crits) \cup Permutations(Reports)
=============================================================================
