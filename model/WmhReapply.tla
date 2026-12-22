----------------------------- MODULE WmhReapply ----------------------------
(***************************************************************************)
(* WMH: stricter values and erased text after going back to a backup.      *)
(* It states the intended design of docs/detail.md (chapter 12, WMH-37).   *)
(*                                                                         *)
(* One record with one text.  shut: it may not be sent to one provider.    *)
(* gone: the text was erased.  Going back to a backup must undo neither.   *)
(* It may leave the record stricter than it was; a person can loosen it    *)
(* again.                                                                  *)
(*                                                                         *)
(* A change writes its note beside the backups first, then saves.  When it *)
(* stops in between, nothing is saved and one note too many remains.  Only *)
(* "shut" and "gone" are noted; loosening is not.  Notes are never         *)
(* removed.  What counts for a backup is what was noted after it, so that  *)
(* is kept with the backup here (after).                                   *)
(*                                                                         *)
(* Going back has two steps: read the last database (when it can be read), *)
(* then write the backup's content back.  A change, a backup and a restore *)
(* take the same key, a file outside the database, so that none of them    *)
(* starts while another is under way.                                      *)
(*                                                                         *)
(* truth is what the record must be at least: the judgements in the order  *)
(* they were saved, laid over the content of the backup.  It is not part   *)
(* of the product.                                                         *)
(*                                                                         *)
(* Erasing also rewrites the backups themselves.  That is left out, as if  *)
(* every backup were a copy that could not be reached.                     *)
(*                                                                         *)
(* Weak names the rules left out on purpose:                               *)
(*   "note-first"      save first, note after; what could not be noted is  *)
(*                     noted later, if the database can still be read      *)
(*   "strict-only"     note loosening too, before saving, and take the     *)
(*                     last value noted                                    *)
(*   "each-record"     a database that can be read is believed even for a  *)
(*                     record it does not hold                             *)
(*   "one-at-a-time"   a backup may be made between a note and its save    *)
(*   "others-wait"     changes are let in between the two steps of going   *)
(*                     back                                                *)
(*   "one-restore"     the sign "going back" is kept in the database, not  *)
(*                     in a key outside: when the database cannot be read, *)
(*                     a second restore can start, and changes are let in  *)
(*                     as soon as one of the two has written back          *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS MaxBackups, Weak

VARIABLES
  db,        \* [there, shut, gone]: the record in the database
  truth,     \* [shut, gone]
  backups,   \* set of [db, after, truth]
  op,        \* the change under way: [kind, saved], or None
  unsaid,    \* saved, but the note is still missing (only when "note-first" is left out)
  ok,        \* the database can be read
  going,     \* restores that have read, not yet written back: set of [db, truth, noted, no, signed]
  born       \* the record is made once; its ID is never used for another

vars == <<db, truth, backups, op, unsaid, ok, going, born>>
Off(w) == w \in Weak

Clean  == [shut |-> FALSE, gone |-> FALSE]
Absent == [there |-> FALSE, shut |-> FALSE, gone |-> FALSE]
None   == [kind |-> "none", saved |-> FALSE]
Kinds  == {"shut", "open", "gone"}

\* The effect of a judgement on a pair [shut, gone], and on the record.
Judge(v, k) == CASE k = "shut" -> [v EXCEPT !.shut = TRUE]
                 [] k = "open" -> [v EXCEPT !.shut = FALSE]
                 [] k = "gone" -> [v EXCEPT !.gone = TRUE]
NoteAll(v, ks) == [shut |-> v.shut \/ "shut" \in ks, gone |-> v.gone \/ "gone" \in ks]

Noted(k)  == {[b EXCEPT !.after = Judge(@, k)] : b \in backups}
Judged(k) == {IF b.db.there THEN [b EXCEPT !.truth = Judge(@, k)] ELSE b : b \in backups}

Init ==
  /\ db = Absent /\ truth = Clean /\ backups = {} /\ op = None
  /\ unsaid = {} /\ ok = TRUE /\ going = {} /\ born = FALSE

\* The key is free.  Without the key outside, a restore that found the
\* database unreadable is seen by nobody.
Free == ok /\ op = None /\ (Off("others-wait") \/ \A g \in going : Off("one-restore") /\ ~g.signed)

\* The database can no longer be read.  A change under way is lost.
Break == ok /\ ok' = FALSE /\ op' = None /\ UNCHANGED <<db, truth, backups, unsaid, going, born>>

Create ==
  /\ Free /\ ~born /\ born' = TRUE
  /\ db' = [there |-> TRUE, shut |-> FALSE, gone |-> FALSE] /\ truth' = Clean
  /\ UNCHANGED <<backups, op, unsaid, ok, going>>

NotedBefore(k) == IF k = "open" THEN Off("strict-only") ELSE ~Off("note-first")

Begin(k) ==
  /\ Free /\ db.there
  /\ CASE k = "shut" -> ~db.shut [] k = "open" -> db.shut [] k = "gone" -> ~db.gone
  /\ op' = [kind |-> k, saved |-> FALSE]
  /\ backups' = IF NotedBefore(k) THEN Noted(k) ELSE backups
  /\ UNCHANGED <<db, truth, unsaid, ok, going, born>>

Save ==
  /\ op # None /\ ~op.saved
  /\ db' = Judge(db, op.kind) /\ truth' = Judge(truth, op.kind)
  /\ backups' = Judged(op.kind)
  /\ going' = {[g EXCEPT !.truth = Judge(@, op.kind)] : g \in going}
  /\ op' = IF NotedBefore(op.kind) \/ op.kind = "open" THEN None ELSE [op EXCEPT !.saved = TRUE]
  /\ UNCHANGED <<unsaid, ok, born>>

NoteAfter ==
  /\ op.saved /\ backups' = Noted(op.kind) /\ op' = None
  /\ UNCHANGED <<db, truth, unsaid, ok, going, born>>

\* The process ends here, with or without the machine.
Stop ==
  /\ op # None /\ op' = None
  /\ unsaid' = IF op.saved THEN unsaid \cup {op.kind} ELSE unsaid
  /\ UNCHANGED <<db, truth, backups, ok, going, born>>

CatchUp ==
  /\ ok /\ op = None /\ unsaid # {}
  /\ backups' = {[b EXCEPT !.after = NoteAll(@, unsaid)] : b \in backups} /\ unsaid' = {}
  /\ UNCHANGED <<db, truth, op, ok, going, born>>

Backup ==
  /\ IF Off("one-at-a-time") THEN ok /\ going = {} /\ ~op.saved ELSE Free
  /\ Cardinality(backups) < MaxBackups
  /\ backups' = backups \cup {[db |-> db, after |-> Clean, truth |-> truth]}
  /\ UNCHANGED <<db, truth, op, unsaid, ok, going, born>>

MayStart == going = {} \/ (Off("one-restore") /\ Cardinality(going) < 2 /\ (ok => \A g \in going : ~g.signed))

Read(b) ==
  LET believed == ok /\ (db.there \/ Off("each-record"))
      notes == IF ok THEN NoteAll(b.after, unsaid) ELSE b.after
      seen == IF believed THEN [shut |-> db.shut, gone |-> db.gone] ELSE notes IN
  /\ op = None /\ MayStart
  /\ going' = going \cup {[db |-> IF b.db.there THEN [there |-> TRUE, shut |-> b.db.shut \/ seen.shut, gone |-> b.db.gone \/ seen.gone] ELSE Absent,
                           truth |-> b.truth,
                           noted |-> b.db.there /\ ~believed /\ notes.shut /\ ~b.db.shut,
                           no |-> IF \E g \in going : g.no = 1 THEN 2 ELSE 1,
                           signed |-> ok]}
  /\ UNCHANGED <<db, truth, backups, op, unsaid, ok, born>>

WriteBack == \E g \in going :
  /\ op = None
  /\ db' = g.db /\ truth' = g.truth /\ ok' = TRUE
  /\ going' = going \ {g} /\ unsaid' = {}
  /\ UNCHANGED <<backups, op, born>>

StopRestore == \E g \in going : going' = going \ {g} /\ UNCHANGED <<db, truth, backups, op, unsaid, ok, born>>

Next ==
  \/ Create \/ Save \/ NoteAfter \/ Stop \/ CatchUp \/ Backup \/ Break \/ WriteBack \/ StopRestore
  \/ \E k \in Kinds : Begin(k)
  \/ \E b \in backups : Read(b)
Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* However often the machine stops, the database breaks, and someone goes back:
WMH37_StricterStays == db.there => (truth.shut => db.shut)
WMH37_ErasedStays   == db.there => (truth.gone => db.gone)
\* With the design, no note is ever missing.
NothingUnsaid == unsaid = {} /\ ~op.saved

\* These must be possible.
Never_FromTheNotes == \A g \in going : ~g.noted
Never_BackFromAbsence == ~(born /\ ~db.there /\ \E g \in going : g.db.there /\ g.db.shut)

\* Known: going back may leave the record stricter than the last judgement.
F3_NotStricter == db.there => (db.shut => truth.shut)
=============================================================================
