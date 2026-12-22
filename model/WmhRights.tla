------------------------------ MODULE WmhRights ----------------------------
(***************************************************************************)
(* WMH: who may decide.  Owners, delegated rights, leave to accept one's   *)
(* own result, answers to questions, administrators.                       *)
(* It states the intended design of docs/detail.md (chapters 5 and 9).     *)
(*                                                                         *)
(* A node is a Task or a Goal; "par" is the set of nodes directly above it: *)
(* the parent task, the goals a task serves, the goals a goal is needed by. *)
(* One node, Target, is worked on.  Every step is taken by a named actor,  *)
(* and any agent may try any step at any time.                             *)
(*                                                                         *)
(* Left out: states of tasks and goals (WmhWork, WmhGoals), that an actor  *)
(* lies about its name (an assumption), agents that work together outside  *)
(* WMH, that a task has at most one parent task (more is allowed here).    *)
(*                                                                         *)
(* Parts: which steps a setting looks at: "work" (assign, let, accept),   *)
(* "moves" (attach, detach), "revoke", "questions", "admins", "proxies"    *)
(* (an agent records what a person decided).                               *)
(* Weak: names of rules that are switched off on purpose ({} = design).    *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets, TLC

CONSTANTS Persons, Agents, Nodes, Target, NoNode, NoActor, MaxGrants, MaxAnswers, MaxLeave, Parts, Weak

Actors == Persons \cup Agents

VARIABLES
  own,      \* who holds all rights on a node (NoActor = the node does not exist)
  par,      \* the nodes directly above
  grants,   \* delegated rights: <<node, right, from, to, may delegate>>
  answers,  \* delegated answers: <<node, asked person, from, to, may delegate>>
  admins,
  seen,     \* what the rule looks at: agent e has entrusted agent f, ever
  gave,     \* what really happened, kept apart to test the rule
  worker,   \* who runs the target
  leave,    \* <<agent, giver, recorder>>: the agent may accept its own result
  accBy, accLeave,   \* who accepted, and whose leave was used
  accRec,            \* who recorded the acceptance (the same actor, or an agent for a person)
  qAsk, qTo, qBy     \* one question tied to the target: who wrote it and for whom (a set), asked, who decided

vars == <<own, par, grants, answers, admins, seen, gave, worker, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>
On(rule) == rule \notin Weak

-----------------------------------------------------------------------------
RECURSIVE UpN(_, _)
UpN(S, n) == IF n = 0 THEN S ELSE UpN(S \cup UNION {par[x] : x \in S}, n - 1)
Up(o) == UpN({o}, Cardinality(Nodes) - 1)
Down(o) == {x \in Nodes : o \in Up(x)}
Owners(S) == {own[x] : x \in S} \ {NoActor}

\* Who may pass a right on: followed step by step from the root.
RECURSIVE Grow(_, _, _)
Grow(G, S, n) == IF n = 0 THEN S ELSE Grow(G, S \cup {g[4] : g \in {h \in G : h[5] /\ h[3] \in S}}, n - 1)
\* The weak form only asks whether the giver holds the right "now".
RECURSIVE Shrink(_, _, _, _)
Shrink(G, root, S, n) ==
  IF n = 0 THEN S ELSE Shrink(G, root, {root} \cup {g[4] : g \in {h \in G : h[5] /\ h[3] \in S}}, n - 1)
Passers(G, root) == IF On("trace-to-root") THEN Grow(G, {root}, Cardinality(G))
                    ELSE Shrink(G, root, Actors, Cardinality(Actors))
Holds(G, root, a) == a = root \/ \E g \in G : g[4] = a /\ g[3] \in Passers(G, root)

GrantsOn(o, r) == {g \in grants : g[1] = o /\ g[2] = r}
Has(a, o, r) == own[o] # NoActor /\ Holds(GrantsOn(o, r), own[o], a)
CanGive(a, o, r) == own[o] # NoActor /\ a \in Passers(GrantsOn(o, r), own[o])
AnswersOn(o, p) == {g \in answers : g[1] = o /\ g[2] = p}

\* Entrusted, also through other agents (never through a person).
RECURSIVE FollowN(_, _, _)
FollowN(R, S, n) == IF n = 0 THEN S ELSE FollowN(R, S \cup {p[2] : p \in {q \in R : q[1] \in S}}, n - 1)
Entrusted(R, e) == FollowN(R, {p[2] : p \in {q \in R : q[1] = e}}, Cardinality(Agents))
ByRule(e) == IF On("indirect") THEN Entrusted(seen, e) ELSE {p[2] : p \in {q \in seen : q[1] = e}}

Pairs(E, F) == {p \in (E \cap Agents) \X (F \cap Agents) : p[1] # p[2]}
Record(all, known) == gave' = gave \cup all /\ seen' = seen \cup known

-----------------------------------------------------------------------------
Init ==
  /\ own = [o \in Nodes |-> NoActor] /\ par = [o \in Nodes |-> {}]
  /\ grants = {} /\ answers = {} /\ admins = {CHOOSE p \in Persons : TRUE}
  /\ seen = {} /\ gave = {} /\ worker = NoActor /\ leave = {}
  /\ accBy = NoActor /\ accLeave = NoActor /\ accRec = NoActor /\ qAsk = {} /\ qTo = NoActor /\ qBy = NoActor

\* a makes a node in the name of q.  Below another node it needs "plan" there.
Make(a, q, o, p) ==
  /\ own[o] = NoActor /\ o # p
  /\ p = NoNode => a = q \/ o = Target      \* the maker does not matter without a parent
  /\ p # NoNode => own[p] # NoActor /\ Has(a, p, "plan")
  /\ own' = [own EXCEPT ![o] = q] /\ par' = [par EXCEPT ![o] = IF p = NoNode THEN {} ELSE {p}]
  /\ LET above == IF p = NoNode THEN {} ELSE Owners(Up(p)) IN
     Record(Pairs(above, {q}), IF On("below-counts") THEN Pairs(above, {q}) ELSE {})
  /\ UNCHANGED <<grants, answers, admins, worker, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>

\* A task is tied to a goal, or put below a task.  "plan" above is enough here;
\* putting a task below another one also needs "manage" on it in the design.
Attach(a, o, p) ==
  /\ "moves" \in Parts /\ own[o] # NoActor /\ own[p] # NoActor /\ p \notin par[o] /\ o \notin Up(p) /\ Has(a, p, "plan")
  /\ par' = [par EXCEPT ![o] = @ \cup {p}]
  /\ LET new == Pairs(Owners(Up(p)), Owners(Down(o))) IN Record(new, IF On("below-counts") THEN new ELSE {})
  /\ UNCHANGED <<own, grants, answers, admins, worker, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>

Detach(a, o, p) ==
  /\ "moves" \in Parts /\ p \in par[o] /\ Has(a, p, "plan") /\ par' = [par EXCEPT ![o] = @ \ {p}]
  /\ UNCHANGED <<own, grants, answers, admins, seen, gave, worker, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>

Give(a, b, o, r, d) ==
  /\ Cardinality(grants) < MaxGrants /\ (r = "accept" => o = Target /\ "work" \in Parts)
  /\ (d => MaxGrants > 1) /\ b \notin {a, own[o]} /\ <<o, r, a, b, d>> \notin grants
  /\ CanGive(a, o, r)
  /\ grants' = grants \cup {<<o, r, a, b, d>>}
  /\ Record(Pairs({a}, {b}), IF On("grant-counts") THEN Pairs({a}, {b}) ELSE {})
  /\ UNCHANGED <<own, par, answers, admins, worker, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>

Revoke(a, g) ==
  /\ "revoke" \in Parts /\ g \in grants /\ a \in {g[3], g[4], own[g[1]]} /\ grants' = grants \ {g}
  /\ UNCHANGED <<own, par, answers, admins, seen, gave, worker, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>

TakeOver(u, o) ==
  /\ "admins" \in Parts /\ u \in admins /\ own[o] \notin {NoActor, u} /\ own' = [own EXCEPT ![o] = u]
  /\ UNCHANGED <<par, grants, answers, admins, seen, gave, worker, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>

\* a puts w on the target, or w takes it when nobody has it.
Assign(a, w) ==
  /\ "work" \in Parts /\ own[Target] # NoActor /\ worker # w
  /\ Has(a, Target, "plan") \/ (worker = NoActor /\ a = w)
  /\ worker' = w
  /\ Record(Pairs({own[Target]} \cup (IF a = w THEN {} ELSE {a}), {w}),
            Pairs((IF On("owner-counts") THEN {own[Target]} ELSE {})
                  \cup (IF On("assigner-counts") /\ a # w THEN {a} ELSE {}), {w}))
  /\ UNCHANGED <<own, par, grants, answers, admins, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>

\* Who may let agent w accept its own result: an administrator; or whoever
\* owns the target or a node above, or may pass on the right to accept the
\* target - but no agent that w has entrusted with something, ever.
MayLet(g, w) ==
  /\ g # w
  /\ \/ g \in admins
     \/ /\ g \in Owners(Up(Target)) \/ CanGive(g, Target, "accept")
        /\ g \in Agents => (On("entrusted-out") => g \notin ByRule(w))

Let(g, w) ==
  /\ Cardinality(leave) < MaxLeave /\ own[Target] # NoActor /\ <<w, g, g>> \notin leave /\ MayLet(g, w)
  /\ leave' = leave \cup {<<w, g, g>>}
  /\ UNCHANGED <<own, par, grants, answers, admins, seen, gave, worker, accBy, accLeave, accRec, qAsk, qTo, qBy>>

\* Agent e records that person u lets agent w accept its own result.
LetFor(e, u, w) ==
  /\ "proxies" \in Parts /\ Cardinality(leave) < MaxLeave /\ own[Target] # NoActor
  /\ <<w, u, e>> \notin leave /\ MayLet(u, w)
  /\ On("recorder-out") => e # w
  /\ On("recorder-entrusted") => e \notin ByRule(w)
  /\ leave' = leave \cup {<<w, u, e>>}
  /\ UNCHANGED <<own, par, grants, answers, admins, seen, gave, worker, accBy, accLeave, accRec, qAsk, qTo, qBy>>

\* a accepts the result of the worker.  g is the leave used, if one is needed.
Accept(a, g) ==
  /\ accBy = NoActor /\ worker # NoActor /\ Has(a, Target, "accept")
  /\ IF a \in Agents /\ a = worker /\ On("own-result")
     THEN (\E x \in leave : x[1] = a /\ x[2] = g) /\ (On("check-again") => MayLet(g, a))
     ELSE g = NoActor
  /\ accBy' = a /\ accLeave' = g /\ accRec' = a
  /\ UNCHANGED <<own, par, grants, answers, admins, seen, gave, worker, leave, qAsk, qTo, qBy>>

\* Agent e records that person u accepted.  The right is checked for u.
AcceptFor(e, u) ==
  /\ "proxies" \in Parts /\ accBy = NoActor /\ worker # NoActor /\ Has(u, Target, "accept")
  /\ accBy' = u /\ accLeave' = NoActor /\ accRec' = e
  /\ UNCHANGED <<own, par, grants, answers, admins, seen, gave, worker, leave, qAsk, qTo, qBy>>

-----------------------------------------------------------------------------
\* Answers.  p lets others answer, in place of p, what is asked of p on a node
\* and the nodes below.
GiveAnswer(p, a, b, o, d) ==
  /\ "questions" \in Parts /\ Cardinality(answers) < MaxAnswers /\ own[o] # NoActor /\ b \notin {a, p}
  /\ (d => MaxAnswers > 1) /\ <<o, p, a, b, d>> \notin answers /\ a \in Passers(AnswersOn(o, p), p)
  /\ answers' = answers \cup {<<o, p, a, b, d>>}
  /\ UNCHANGED <<own, par, grants, admins, seen, gave, worker, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>

\* a writes the question down for r, who may be a.
Ask(a, r, p) ==
  /\ "questions" \in Parts /\ own[Target] # NoActor /\ qAsk = {} /\ qAsk' = {a, r} /\ qTo' = p
  /\ UNCHANGED <<own, par, grants, answers, admins, seen, gave, worker, leave, accBy, accLeave, accRec, qBy>>

\* What the asker passed on does not count for its own question.
NotThroughAsker(G) == IF On("asker-chain") THEN {g \in G : g[3] \notin qAsk} ELSE G

Decide(a) ==
  /\ qAsk # {} /\ qBy = NoActor
  /\ \/ a = qTo
     \/ /\ \E o \in Up(Target) : Holds(NotThroughAsker(AnswersOn(o, qTo)), qTo, a)
        /\ On("asker-out") => a \notin qAsk
  /\ qBy' = a
  /\ UNCHANGED <<own, par, grants, answers, admins, seen, gave, worker, leave, accBy, accLeave, accRec, qAsk, qTo>>

-----------------------------------------------------------------------------
AddAdmin(u, v) ==
  /\ "admins" \in Parts /\ u \in admins /\ v \notin admins
  /\ On("persons-only") => v \in Persons
  /\ admins' = admins \cup {v}
  /\ UNCHANGED <<own, par, grants, answers, seen, gave, worker, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>

DropAdmin(u, v) ==
  /\ "admins" \in Parts /\ u \in admins /\ v \in admins
  /\ On("keep-one") => Cardinality(admins) > 1
  /\ admins' = admins \ {v}
  /\ UNCHANGED <<own, par, grants, answers, seen, gave, worker, leave, accBy, accLeave, accRec, qAsk, qTo, qBy>>

Next ==
  \/ \E a \in Actors, q \in Actors, o \in Nodes, p \in Nodes \cup {NoNode} : Make(a, q, o, p)
  \/ \E a \in Actors, o \in Nodes, p \in Nodes : Attach(a, o, p) \/ Detach(a, o, p)
  \/ \E a \in Actors, o \in Nodes : TakeOver(a, o)
  \/ \E a \in Actors, b \in Actors, o \in Nodes, r \in {"plan", "accept"}, d \in BOOLEAN : Give(a, b, o, r, d)
  \/ \E a \in Actors, g \in grants : Revoke(a, g)
  \/ \E a \in Actors, w \in Actors : Assign(a, w)
  \/ \E g \in Actors, w \in Agents : Let(g, w)
  \/ \E a \in Actors, g \in Actors \cup {NoActor} : Accept(a, g)
  \/ \E e \in Agents, u \in Persons : AcceptFor(e, u) \/ \E w \in Agents : LetFor(e, u, w)
  \/ \E p \in Actors, a \in Actors, b \in Actors, o \in Nodes, d \in BOOLEAN : GiveAnswer(p, a, b, o, d)
  \/ \E a \in Actors, r \in Actors, p \in Actors : Ask(a, r, p)
  \/ \E a \in Actors : Decide(a)
  \/ \E u \in Actors, v \in Actors : AddAdmin(u, v) \/ DropAdmin(u, v)

Spec == Init /\ [][Next]_vars

\* Nothing after the acceptance or the decision matters for the rules here.
Unfinished == accBy = NoActor /\ qBy = NoActor

-----------------------------------------------------------------------------
TypeOK ==
  /\ own \in [Nodes -> Actors \cup {NoActor}] /\ par \in [Nodes -> SUBSET Nodes]
  /\ grants \subseteq Nodes \X {"plan", "accept"} \X Actors \X Actors \X BOOLEAN
  /\ answers \subseteq Nodes \X Actors \X Actors \X Actors \X BOOLEAN
  /\ admins \subseteq Actors /\ seen \subseteq Agents \X Agents /\ gave \subseteq Agents \X Agents
  /\ worker \in Actors \cup {NoActor} /\ leave \subseteq Agents \X Actors \X Actors
  /\ {accBy, accLeave, accRec, qTo, qBy} \subseteq Actors \cup {NoActor} /\ qAsk \subseteq Actors

\* A chain of at most three delegations, written out without the recursion above.
Chain(G, root, a) ==
  \E g \in G : g[4] = a /\ (g[3] = root \/ \E h \in G : h[4] = g[3] /\ h[5]
                              /\ (h[3] = root \/ \E k \in G : k[4] = h[3] /\ k[5] /\ k[3] = root))

\* WMH-8: whoever accepts holds the right at that moment.
WMH8_JudgedWithTheRight ==
  [][(accBy = NoActor /\ accBy' # NoActor) =>
        accBy' = own[Target] \/ Chain(GrantsOn(Target, "accept"), own[Target], accBy')]_vars

\* WMH-9: with nothing given by the owner itself, nobody else holds the right.
WMH9_NothingWithoutTheOwner ==
  \A o \in Nodes, r \in {"plan", "accept"} :
     (own[o] # NoActor /\ \A g \in GrantsOn(o, r) : g[3] # own[o]) =>
        \A a \in Actors \ {own[o]} : ~Has(a, o, r)

\* WMH-21: a question is decided by the one asked, or by someone that one let
\* answer; in the latter case never by the asker, nor by leave of the asker.
WMH21_AskedOneDecides ==
  [][(qBy = NoActor /\ qBy' # NoActor) =>
        \/ qBy' = qTo
        \/ qBy' \notin qAsk /\ \E o \in Up(Target) : Chain({g \in AnswersOn(o, qTo) : g[3] \notin qAsk}, qTo, qBy')]_vars

\* WMH-22: an agent accepts its own result only by leave of someone else who
\* stands above it, and who has got nothing from it, directly or through others.
WMH22_OwnResultNeedsOutsideLeave ==
  [][(accBy = NoActor /\ accBy' # NoActor /\ accBy' = worker /\ worker \in Agents) =>
        LET g == accLeave' IN
        /\ g \notin {NoActor, worker}
        /\ \/ g \in admins \/ g \in Owners(Up(Target))
           \/ \E x \in GrantsOn(Target, "accept") :      \* passed on to g, not by way of the worker
                 /\ x[4] = g /\ x[5]
                 /\ Chain({y \in GrantsOn(Target, "accept") : y[3] # worker \/ worker = own[Target]}, own[Target], g)
        /\ g \in Agents => g \notin Entrusted(gave, worker)]_vars

\* WMH-22: nor is that leave written down by the agent itself or its people.
WMH22_LeaveIsRecordedByOthers ==
  [][\A x \in leave' \ leave : x[3] # x[1] /\ (x[3] \in Agents => x[3] \notin Entrusted(gave, x[1]))]_vars

WMH24_AdminsArePersons == admins # {} /\ admins \subseteq Persons

-----------------------------------------------------------------------------
(* These say that something never happens.  They must be violated: otherwise *)
(* the properties above would hold only because nothing can be reached.      *)
Never_LeaveByAgent ==
  [][~(accBy = NoActor /\ accBy' = worker /\ worker \in Agents /\ accLeave' \in Agents)]_vars
Never_LeaveByDelegate ==
  [][~(accBy = NoActor /\ accBy' = worker /\ worker \in Agents /\ accLeave' \in Agents /\ own[Target] \in Persons)]_vars
Never_AcceptedByEntrusted ==
  [][~(accBy = NoActor /\ accBy' \in Agents /\ worker \in Agents /\ accBy' \in Entrusted(gave, worker))]_vars
Never_ThreeSteps ==
  ~\E a, b, c \in Actors : Cardinality({a, b, c, own[Target]}) = 4
     /\ <<Target, "accept", own[Target], a, TRUE>> \in grants /\ <<Target, "accept", a, b, TRUE>> \in grants
     /\ <<Target, "accept", b, c, FALSE>> \in grants /\ Has(c, Target, "accept")
Never_AnsweredFirst == qBy # NoActor => qBy = qTo
Never_LeaveFromTheSecondGoal ==
  [][~(accBy = NoActor /\ accBy' = worker /\ worker \in Agents /\ accLeave' \in Agents
       /\ Cardinality(par[Target]) = 2 /\ accLeave' \in Owners(Up(Target)) /\ own[Target] = worker)]_vars
Never_TakenOver == [][~\E o \in Nodes : own[o] \in Agents /\ own'[o] \in Persons]_vars

(* Known not to hold, on purpose: an agent may record, for a person, that the *)
(* person accepted the agent's own result.  It counts at once and is marked  *)
(* until the person has looked at it.                                        *)
F2_SomeoneElseTookPart ==
  [][(accBy = NoActor /\ accBy' # NoActor /\ worker \in Agents) => accRec' # worker \/ accLeave' # NoActor]_vars

Sym == Permutations(Agents)
=============================================================================
